//! The shape of the `login` topic.

use serde::Serialize;

/// Where a login is. The first two are intermediate; the rest are how it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum LoginState {
    Started,
    Waiting,
    Succeeded,
    Failed,
    Cancelled,
    TimedOut,
    NeedsTerminal,
}

/// One login as the topic shows it. `prompt` is what the CLI printed: untrusted, shown by the
/// client and written nowhere else.
#[derive(Clone, Serialize)]
pub struct Progress {
    /// Vendor name.
    pub vendor: String,
    /// The login's identity.
    pub login_id: String,
    /// Where it is.
    pub state: LoginState,
    /// The CLI's lines.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prompt: String,
}

impl std::fmt::Debug for Progress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Progress")
            .field("vendor", &self.vendor)
            .field("login_id", &self.login_id)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}
