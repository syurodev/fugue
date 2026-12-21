//! The composer values' mapping, the prompt cap and the redacted `Debug` of a prompt request.

use super::*;
use crate::allowlist::{check, CallKind, QUEUE_PROMPT, SEND, STEER};
use crate::composer_session::{Enter, QueuedPrompt, SessionComposer};
use prost::Message;

#[test]
fn a_prompt_over_the_cap_or_empty_does_not_fit() {
    assert!(prompt_fits("hi"));
    assert!(!prompt_fits("  \n "));
    assert!(prompt_fits(&"a".repeat(MAX_PROMPT_BYTES)));
    assert!(!prompt_fits(&"a".repeat(MAX_PROMPT_BYTES + 1)));
}

#[test]
fn the_largest_prompt_with_its_ids_fits_the_queue_row_and_prints_no_text() {
    let text = "é".repeat(MAX_PROMPT_BYTES / 2);
    let queue = pb::QueuePromptRequest { command_id: "c".repeat(36), session_id: "s".repeat(256), text, attachments: Vec::new() };
    assert!(check(QUEUE_PROMPT, CallKind::Unary, queue.encode_to_vec().len()).is_ok());
    let small =
        pb::QueuePromptRequest { command_id: "c".into(), session_id: "s".into(), text: "my secret prompt".into(), attachments: vec![] };
    assert!(!format!("{small:?}").contains("secret"));
}

#[test]
fn the_largest_prompt_with_its_ids_fits_the_send_and_steer_rows() {
    let text = "é".repeat(MAX_PROMPT_BYTES / 2);
    let send = pb::SendRequest { command_id: "c".repeat(36), session_id: "s".repeat(256), text: text.clone(), attachments: Vec::new() };
    let steer = pb::SteerRequest { command_id: "c".repeat(36), session_id: "s".repeat(256), text, attachments: Vec::new() };
    assert!(check(SEND, CallKind::Unary, send.encode_to_vec().len()).is_ok());
    assert!(check(STEER, CallKind::Unary, steer.encode_to_vec().len()).is_ok());
}

#[test]
fn a_prompt_is_not_in_the_debug_text_of_its_request() {
    let send = pb::SendRequest { command_id: "c1".into(), session_id: "s1".into(), text: "my secret prompt".into(), attachments: vec![] };
    let steer = pb::SteerRequest { command_id: "c2".into(), session_id: "s2".into(), text: "my secret prompt".into(), attachments: vec![] };
    for text in [format!("{send:?}"), format!("{steer:?}")] {
        assert!(!text.contains("secret"), "{text}");
        assert!(text.contains("text_bytes: 16"), "{text}");
    }
}

#[test]
fn a_draft_decodes_with_the_hosts_groups_reasons_and_effort_note() {
    let response = pb::GetDraftComposerResponse {
        choice: Some(pb::DraftChoice { vendor: pb::Vendor::Codex as i32, model: "m1".into(), ..Default::default() }),
        send_blocked: true,
        send_hint: "no folder".into(),
        groups: vec![
            pb::ModelMenuGroup {
                vendor: pb::Vendor::Claude as i32,
                title: "Claude".into(),
                reason: "Could not check".into(),
                rows: vec![pb::ModelMenuRow { is_default: true, label: "Default".into(), ..Default::default() }],
                loading: true,
                ..Default::default()
            },
            pb::ModelMenuGroup { vendor: 99, title: "Other".into(), ..Default::default() },
        ],
        effort_reset_note: "Effort reset".into(),
        ..Default::default()
    };
    let draft: Draft = response.into();
    assert_eq!(draft.choice.vendor, Some(VendorKind::Codex));
    assert!(draft.send_blocked && draft.loading());
    assert_eq!(draft.groups[0].reason, "Could not check");
    assert!(draft.groups[0].rows[0].is_default);
    assert_eq!(draft.groups[1].vendor, VendorKind::Other);
    assert_eq!(draft.effort_reset_note, "Effort reset");
}

#[test]
fn a_composer_state_keeps_the_locked_line_and_the_modes() {
    let response = pb::GetComposerStateResponse {
        stopped: true,
        send_resumes: false,
        banner: Some(pb::StoppedBanner { locked_text: "Follows its lead".into(), ..Default::default() }),
        permission_options: vec![pb::PermissionMode { id: "plan".into(), label: "Plan".into(), auto_approves: false }],
        permission_chip: Some(pb::PermissionChip { label: "Plan".into(), read_only: true, ..Default::default() }),
        ..Default::default()
    };
    let state: SessionComposer = response.into();
    assert!(state.stopped && !state.send_resumes);
    assert_eq!(state.locked_text, "Follows its lead");
    assert_eq!(state.modes.len(), 1);
    assert!(state.mode_chip.read_only);
}

#[test]
fn a_composer_state_keeps_the_hosts_action_reason_session_facts_and_queue() {
    let response = pb::GetComposerStateResponse {
        enter_action: pb::ComposerAction::Queue as i32,
        blocked_reason: String::new(),
        session: Some(pb::ComposerSession {
            vendor: pb::Vendor::Agy as i32,
            state: "running".into(),
            activity: "requesting".into(),
            model: "m".into(),
            workspace_id: "w1".into(),
            permission_mode: "plan".into(),
            activity_label: "Requesting…".into(),
            activity_thinking_tokens: 1234,
            activity_thinking_tokens_label: "1,234 thinking tokens".into(),
        }),
        queue: vec![pb::QueuedPrompt { id: "q1".into(), preview: "next thing".into(), attachment_count: 0 }],
        queue_max: 10,
        queue_notice: "1 queued message was not sent: the turn failed.".into(),
        ..Default::default()
    };
    let state: SessionComposer = response.into();
    assert_eq!(state.enter, Enter::Queue);
    assert_eq!(
        (state.session.vendor, state.session.state.as_str(), state.session.activity.as_str()),
        (Some(VendorKind::Agy), "running", "requesting")
    );
    assert_eq!((state.session.workspace_id.as_str(), state.session.permission_mode.as_str()), ("w1", "plan"));
    assert_eq!(
        (state.session.activity_label.as_str(), state.session.thinking_tokens_label.as_str()),
        ("Requesting…", "1,234 thinking tokens")
    );
    assert_eq!(state.queue, [QueuedPrompt { id: "q1".into(), preview: "next thing".into() }]);
    assert_eq!(state.queue_max, 10);
    assert_eq!(state.queue_notice, "1 queued message was not sent: the turn failed.");
}

#[test]
fn an_action_the_client_does_not_know_blocks_and_carries_the_hosts_reason() {
    let blocked: SessionComposer = pb::GetComposerStateResponse {
        enter_action: pb::ComposerAction::Blocked as i32,
        blocked_reason: "Waiting for your approval.".into(),
        ..Default::default()
    }
    .into();
    assert_eq!((blocked.enter, blocked.blocked_reason.as_str()), (Enter::Blocked, "Waiting for your approval."));
    let unknown: SessionComposer = pb::GetComposerStateResponse { enter_action: 77, ..Default::default() }.into();
    assert_eq!(unknown.enter, Enter::Blocked, "never a guess that sends");
}

#[test]
fn a_draft_keeps_its_workspace_and_folder() {
    let draft: Draft = pb::GetDraftComposerResponse {
        workspace_name: "fugue".into(),
        folder_name: "app".into(),
        usable_root_names: vec!["app".into(), "docs".into()],
        ..Default::default()
    }
    .into();
    assert_eq!((draft.workspace_name.as_str(), draft.folder_name.as_str()), ("fugue", "app"));
    assert_eq!(draft.usable_roots, ["app", "docs"]);
}

#[test]
fn a_start_without_a_known_vendor_is_refused_not_guessed() {
    assert!(start_vendor(None).is_err());
    assert!(start_vendor(Some(VendorKind::Other)).is_err());
    assert!(matches!(start_vendor(Some(VendorKind::Codex)), Ok(VendorKind::Codex)));
}

#[test]
fn the_first_send_of_a_start_has_an_id_of_its_own_derived_from_the_start() {
    assert_eq!(crate::start_send_id("abc"), "abc.send");
}
