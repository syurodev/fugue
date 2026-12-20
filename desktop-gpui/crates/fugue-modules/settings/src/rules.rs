//! What decides a control or a line of the settings panes, as plain functions over the stores' state, so each rule
//! is a unit test and the views only draw the answer.

use std::hash::{DefaultHasher, Hash, Hasher};

use fugue_store::{LinkState, PreferencesState, MAX_SAVE_BYTES};
use ui_kit::Level;

pub const HIGHER_SCHEMA_NOTICE: &str =
    "These preferences were saved by a newer version of Fugue. They are shown as defaults and left unchanged.";
pub const CONFIRM_BLOCKED: &str = "Only part of this change could be shown, so it can only be rejected.";
pub const SAVE_BLOCKED_BY_PENDING: &str = "Confirm or reject the pending policy change before saving.";
pub const SAVE_OVER_CAP: &str = "The text is over the size the host accepts. Shorten it to save.";

/// The appearance control: usable only on a document this client may write, read successfully, with no write
/// running; read-only on a newer document.
pub fn appearance_enabled(state: &PreferencesState) -> bool {
    state.can_write()
}

/// The warning shown on a document from a newer client.
pub fn higher_schema_notice(state: &PreferencesState) -> Option<&'static str> {
    state.higher_schema().then_some(HIGHER_SCHEMA_NOTICE)
}

/// The buttons of the policy-confirmation card.
#[derive(Debug, PartialEq, Eq)]
pub struct PolicyActions {
    pub confirm: bool,
    pub reject: bool,
    /// Why Confirm is not offered, when the reason is that the change was not shown whole.
    pub hint: Option<&'static str>,
}

/// `can_confirm` is the store's own answer (a change is pending, none is being written, the whole change is on
/// show); the view never widens it. Reject needs only that no write runs: it restores the accepted policy.
pub fn policy_actions(can_confirm: bool, shown_whole: bool, idle: bool) -> PolicyActions {
    PolicyActions { confirm: can_confirm, reject: idle, hint: (!shown_whole).then_some(CONFIRM_BLOCKED) }
}

/// The Save and Reload buttons of the raw editor.
#[derive(Debug, PartialEq, Eq)]
pub struct EditorActions {
    pub save: bool,
    pub reload: bool,
    pub hint: Option<&'static str>,
}

pub struct EditorFacts {
    pub has_detail: bool,
    pub pending: bool,
    pub busy: bool,
    pub validating: bool,
    pub selected: bool,
    pub text_len: usize,
}

/// Save is off while a policy change waits, while a write or a validation runs, with nothing to write on, and when
/// the text is over what can be sent. Reload needs a workspace and no write running.
pub fn editor_actions(f: &EditorFacts) -> EditorActions {
    let over_cap = f.text_len > MAX_SAVE_BYTES;
    let hint = if f.pending {
        Some(SAVE_BLOCKED_BY_PENDING)
    } else if over_cap {
        Some(SAVE_OVER_CAP)
    } else {
        None
    };
    EditorActions { save: f.has_detail && !f.pending && !f.busy && !f.validating && !over_cap, reload: f.selected && !f.busy, hint }
}

/// A fingerprint of the editor's text: its length and a hash. The view keeps one of what it last put in the editor,
/// so it can tell an edited editor from a clean one without a second copy of the configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    len: usize,
    hash: u64,
}

impl Fingerprint {
    pub fn of(text: &str) -> Self {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        Self { len: text.len(), hash: hasher.finish() }
    }
}

/// What the editor does when the host's configuration was replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorSync {
    /// The editor already shows it (a save of this very text): nothing is written to it.
    Adopt,
    /// The editor was clean, or the user asked to reload: it takes the host's text.
    Replace,
    /// The user's unsaved text stays; the host's newer one is only what the next save is compared with.
    Keep,
}

/// `editor` is the text now, `baseline` what the editor last took from the host, `incoming` the host's new text.
/// A stale-hash conflict reloads the host's copy; the draft stays unless the user pressed Reload (`force`), so a
/// save never silently overwrites either side.
pub fn editor_sync(editor: Fingerprint, baseline: Fingerprint, incoming: Fingerprint, force: bool) -> EditorSync {
    if editor == incoming {
        EditorSync::Adopt
    } else if force || editor == baseline {
        EditorSync::Replace
    } else {
        EditorSync::Keep
    }
}

/// The connection pill: its words and how it reads.
pub fn link_status(link: &LinkState) -> (&'static str, Level) {
    match link {
        LinkState::Connected { .. } => ("Connected", Level::Success),
        LinkState::Connecting => ("Connecting", Level::Warning),
        LinkState::Disconnected => ("Disconnected", Level::Warning),
        LinkState::NotRunning => ("Not running", Level::Danger),
        LinkState::Untrusted(_) => ("Untrusted host", Level::Danger),
        LinkState::VersionMismatch { .. } => ("Version mismatch", Level::Danger),
    }
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
