//! A draft's choices: the defaults from the workspace's latest session, the send guard and the
//! effort levels a model offers.

use crate::controls::{Model, EFFORT_LEVELS};

/// The most recent models of one vendor and workspace.
pub const MAX_RECENT_MODELS: usize = 5;

/// What the host's session list says about one session.
#[derive(Debug, Clone, Default)]
#[allow(missing_docs)]
pub struct DraftSession {
    pub vendor: String,
    pub workspace_id: String,
    pub root_name: String,
    pub model: String,
    pub effort: String,
    pub updated_at: String,
}

/// What a draft starts a session with; empty means the vendor's default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct DraftChoice {
    pub vendor: String,
    pub model: String,
    pub effort: String,
    pub permission_mode: String,
    pub workspace_id: String,
    pub root_name: String,
}

/// The vendors of the model menu in display order.
pub const MENU_VENDORS: [&str; 3] = [crate::CLAUDE, crate::CODEX, crate::AGY];

/// The display name; an unknown vendor reads as its own id.
pub fn display_name(vendor: &str) -> &str {
    match vendor {
        crate::CLAUDE => "Claude",
        crate::CODEX => "Codex",
        crate::AGY => "Antigravity",
        other => other,
    }
}

/// Vendor, model, effort and root of the workspace's latest session; Claude otherwise.
pub fn default_draft_choice(workspace_id: &str, usable_roots: &[String], sessions: &[DraftSession]) -> DraftChoice {
    let mut latest: Option<&DraftSession> = None;
    for s in sessions.iter().filter(|s| s.workspace_id == workspace_id && MENU_VENDORS.contains(&s.vendor.as_str())) {
        if latest.is_none_or(|l| s.updated_at > l.updated_at) {
            latest = Some(s);
        }
    }
    let first = usable_roots.first().cloned().unwrap_or_default();
    let workspace_id = workspace_id.to_owned();
    let Some(latest) = latest else {
        return DraftChoice { vendor: crate::CLAUDE.to_owned(), workspace_id, root_name: first, ..DraftChoice::default() };
    };
    let root_name = if usable_roots.contains(&latest.root_name) { latest.root_name.clone() } else { first };
    DraftChoice {
        vendor: latest.vendor.clone(),
        model: latest.model.clone(),
        effort: latest.effort.clone(),
        permission_mode: String::new(),
        workspace_id,
        root_name,
    }
}

/// The hint that blocks the first send, `None` when it may go; unknown workspaces block nothing.
pub fn draft_send_guard(known: bool, usable_roots: &[String], root_name: &str) -> Option<&'static str> {
    if !known {
        None
    } else if usable_roots.is_empty() {
        Some("This workspace has no source folder. Add one in Workspace settings before starting a session.")
    } else if !usable_roots.iter().any(|r| r == root_name) {
        Some("The selected source folder is not part of this workspace. Pick one of its folders in the Workspace chip before starting a session.")
    } else {
        None
    }
}

/// The models the workspace used most recently, newest first, without repeats and defaults.
pub fn recent_models(sessions: &[DraftSession], vendor: &str, workspace_id: &str) -> Vec<String> {
    let mut sorted: Vec<&DraftSession> = sessions.iter().collect();
    sorted.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let mut seen: Vec<String> = Vec::new();
    for s in sorted {
        if s.vendor == vendor && s.workspace_id == workspace_id && !s.model.is_empty() && !seen.contains(&s.model) {
            seen.push(s.model.clone());
            if seen.len() == MAX_RECENT_MODELS {
                break;
            }
        }
    }
    seen
}

/// The answer of one model listing.
#[derive(Debug, Clone, Default)]
#[allow(missing_docs)]
pub struct Listing {
    pub models: Vec<Model>,
    /// Empty when `models` is the vendor's answer.
    pub unavailable_reason: String,
    pub refreshing: bool,
}

/// One entry of the effort menu; an empty id is the vendor's default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct EffortLevel {
    pub id: &'static str,
    pub label: &'static str,
}

/// The levels in order with their menu labels.
pub fn effort_levels() -> [EffortLevel; 6] {
    [("", "Auto"), ("low", "low"), ("medium", "med"), ("high", "high"), ("xhigh", "xhigh"), ("max", "max")]
        .map(|(id, label)| EffortLevel { id, label })
}

/// The levels a vendor with effort accepts at start.
pub fn capability_efforts(has_effort: bool, accepted: &[String]) -> Vec<String> {
    if !has_effort {
        Vec::new()
    } else if accepted.is_empty() {
        EFFORT_LEVELS.map(str::to_owned).to_vec()
    } else {
        accepted.to_vec()
    }
}

/// The levels one model offers: the listing only narrows the capability's `base`.
pub fn efforts_for_model(base: &[String], listing: Option<&Listing>, model_id: &str) -> Vec<String> {
    let listed = listing.filter(|l| l.unavailable_reason.is_empty()).map_or(&[][..], |l| &l.models);
    let found = listed.iter().find(|m| if model_id.is_empty() { m.is_default } else { m.id == model_id });
    match found {
        Some(model) if model.efforts_known => model.efforts.iter().filter(|e| base.contains(e)).cloned().collect(),
        _ => base.to_vec(),
    }
}

/// The hint after a model change reset the effort; empty when the effort stays.
pub fn effort_reset_note(effort: &str, model: &str, offered: &[String]) -> String {
    if effort.is_empty() || offered.iter().any(|o| o == effort) {
        return String::new();
    }
    let model = if model.is_empty() { "the vendor default" } else { model };
    format!("{effort} is not available for {model}; effort reset to the default.")
}

/// The model and effort parts of the model chip.
pub fn model_chip_label(vendor: &str, model: &str, effort: &str, has_effort: bool) -> (String, String) {
    let model = if model.is_empty() { format!("{} default", display_name(vendor)) } else { model.to_owned() };
    (model, if has_effort { effort.to_owned() } else { String::new() })
}
