//! The composer values' mapping, the prompt cap and the redacted `Debug` of a prompt request.

use super::*;
use crate::allowlist::{check, CallKind, SEND, STEER};
use prost::Message;

#[test]
fn a_prompt_over_the_cap_or_empty_does_not_fit() {
    assert!(prompt_fits("hi"));
    assert!(!prompt_fits("  \n "));
    assert!(prompt_fits(&"a".repeat(MAX_PROMPT_BYTES)));
    assert!(!prompt_fits(&"a".repeat(MAX_PROMPT_BYTES + 1)));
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
fn a_session_keeps_the_activity_the_host_reports() {
    let info: SessionInfo =
        pb::VendorSession { session_id: "s".into(), state: "running".into(), activity: "queued".into(), ..Default::default() }.into();
    assert_eq!((info.state.as_str(), info.activity.as_str()), ("running", "queued"));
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
