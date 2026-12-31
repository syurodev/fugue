//! The list shape of one session: the fields of Go's `VendorSessionView` in its order, so that the
//! topic payload is byte for byte the same, and its proto form.

use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_vendorstore::Session as Record;
use serde::Serialize;

fn is_zero_i64(value: &i64) -> bool {
    *value == 0
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Default, Serialize)]
pub(super) struct View {
    pub(super) session_id: String,
    pub(super) vendor: String,
    /// Whose listings and lists the session reads. The list shape does not carry it.
    #[serde(skip)]
    pub(super) account_id: String,
    pub(super) state: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) waiting_reason: String,
    pub(super) created_at: String,
    pub(super) updated_at: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) workspace_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) model: String,
    /// The model as recorded, to decide with: `model` is masked on the way out.
    #[serde(skip)]
    pub(super) model_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) effort: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) permission_mode: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) root_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) close_reason: String,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) resumable: bool,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub(super) resume_block: &'static str,
    /// Only the user's Resume continues it, never a message; only the composer says so.
    #[serde(skip)]
    pub(super) resume_only: bool,
    /// Whether a compaction would shorten the conversation: read only for a ready session, `None` when it could not be.
    /// Only the composer says so.
    #[serde(skip)]
    pub(super) compactable: Option<bool>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) activity: String,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub(super) activity_thinking_tokens: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) subagent_parent_item_id: String,
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub(super) subagent_events: u64,
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub(super) background_agents: u64,
    /// A turn the vendor began by itself runs, and no turn of Fugue's. The state does not say so: it stays `ready`.
    #[serde(skip)]
    pub(super) own_turn: bool,
    /// One is over and its end snapshot is being taken.
    #[serde(skip)]
    pub(super) own_ending: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) last_turn_unknown: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) branch: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) worktree_path: String,
}

impl View {
    pub(super) fn of(info: &Record) -> Self {
        Self {
            session_id: info.id.clone(),
            vendor: info.vendor.clone(),
            account_id: info.account_id.clone(),
            state: info.state.clone(),
            waiting_reason: info.waiting_reason.clone(),
            created_at: info.created_at.clone(),
            updated_at: info.updated_at.clone(),
            workspace_id: info.workspace_id.clone(),
            model: info.model.clone(),
            model_id: info.model.clone(),
            effort: info.effort.clone(),
            permission_mode: info.permission_mode.clone(),
            root_name: info.workspace_root.clone(),
            close_reason: info.close_reason.clone(),
            branch: info.branch.clone(),
            worktree_path: info.worktree_path.clone(),
            ..Self::default()
        }
    }

    pub(super) fn proto(&self) -> pb::VendorSession {
        let vendor = match self.vendor.as_str() {
            "claude" => pb::Vendor::VENDOR_CLAUDE,
            "codex" => pb::Vendor::VENDOR_CODEX,
            "agy" => pb::Vendor::VENDOR_AGY,
            _ => pb::Vendor::VENDOR_UNSPECIFIED,
        };
        pb::VendorSession {
            session_id: self.session_id.clone(),
            vendor: vendor.into(),
            state: self.state.clone(),
            waiting_reason: self.waiting_reason.clone(),
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
            workspace_id: self.workspace_id.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            root_name: self.root_name.clone(),
            title: self.title.clone(),
            permission_mode: self.permission_mode.clone(),
            close_reason: self.close_reason.clone(),
            resumable: self.resumable,
            resume_block: self.resume_block.to_owned(),
            activity: self.activity.clone(),
            activity_thinking_tokens: self.activity_thinking_tokens,
            subagent_parent_item_id: self.subagent_parent_item_id.clone(),
            subagent_events: i32::try_from(self.subagent_events).unwrap_or(i32::MAX),
            background_agents: i32::try_from(self.background_agents).unwrap_or(i32::MAX),
            last_turn_unknown: self.last_turn_unknown,
            branch: self.branch.clone(),
            worktree_path: self.worktree_path.clone(),
            ..Default::default()
        }
    }
}

/// Go's `encoding/json` also escapes these; they can only stand inside strings.
pub(crate) fn go_json(value: &impl Serialize) -> Vec<u8> {
    // Serializing these plain structs cannot fail.
    let text = serde_json::to_string(value).unwrap_or_default();
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_only_the_host_uses_stays_out_of_the_payload() {
        let view = View {
            account_id: "a".to_owned(),
            model_id: "m".to_owned(),
            resume_only: true,
            compactable: Some(true),
            own_turn: true,
            own_ending: true,
            ..View::default()
        };
        assert_eq!(
            String::from_utf8(go_json(&view)).unwrap(),
            r#"{"session_id":"","vendor":"","state":"","created_at":"","updated_at":""}"#
        );
    }
}
