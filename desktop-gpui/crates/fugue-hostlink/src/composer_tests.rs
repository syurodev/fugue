//! The composer values' mapping, the prompt cap and the redacted `Debug` of a prompt request.

use super::*;
use crate::allowlist::{check, CallKind, QUEUE_PROMPT, SEND, STEER};
use crate::composer_session::{Enter, QueuedPrompt, SessionComposer};
use prost::Message;

#[test]
fn a_prompt_over_the_cap_or_empty_does_not_fit() {
    assert!(prompt_fits("hi", false));
    assert!(!prompt_fits("  \n ", false));
    // Attachments alone are a turn.
    assert!(prompt_fits("", true));
    assert!(prompt_fits(&"a".repeat(MAX_PROMPT_BYTES), false));
    assert!(!prompt_fits(&"a".repeat(MAX_PROMPT_BYTES + 1), true));
}

#[test]
fn the_largest_prompt_with_its_ids_fits_the_queue_row_and_prints_no_text() {
    let text = "é".repeat(MAX_PROMPT_BYTES / 2);
    let queue = pb::QueuePromptRequest {
        command_id: "c".repeat(36),
        session_id: "s".repeat(256),
        text,
        attachments: Vec::new(),
        files: Vec::new(),
    };
    assert!(check(QUEUE_PROMPT, CallKind::Unary, queue.encode_to_vec().len()).is_ok());
    let small = pb::QueuePromptRequest {
        command_id: "c".into(),
        session_id: "s".into(),
        text: "my secret prompt".into(),
        attachments: vec![],
        files: vec![],
    };
    assert!(!format!("{small:?}").contains("secret"));
}

#[test]
fn the_largest_prompt_with_its_ids_fits_the_send_and_steer_rows() {
    let text = "é".repeat(MAX_PROMPT_BYTES / 2);
    let send = pb::SendRequest {
        command_id: "c".repeat(36),
        session_id: "s".repeat(256),
        text: text.clone(),
        attachments: Vec::new(),
        compaction: false,
        files: Vec::new(),
    };
    let steer =
        pb::SteerRequest { command_id: "c".repeat(36), session_id: "s".repeat(256), text, attachments: Vec::new(), files: Vec::new() };
    assert!(check(SEND, CallKind::Unary, send.encode_to_vec().len()).is_ok());
    assert!(check(STEER, CallKind::Unary, steer.encode_to_vec().len()).is_ok());
}

#[test]
fn a_prompt_is_not_in_the_debug_text_of_its_request() {
    let send = pb::SendRequest {
        command_id: "c1".into(),
        session_id: "s1".into(),
        text: "my secret prompt".into(),
        attachments: vec![],
        compaction: false,
        files: Vec::new(),
    };
    let steer = pb::SteerRequest {
        command_id: "c2".into(),
        session_id: "s2".into(),
        text: "my secret prompt".into(),
        attachments: vec![],
        files: vec![],
    };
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
            root_name: "app".into(),
            effort: "high".into(),
            resumable: true,
            closable: true,
            background_task_control: true,
            task_background_label: "Background".into(),
            task_stop_label: "Stop".into(),
            background_agents_label: "1 subagent running in the background".into(),
            send_now_label: "Send now".into(),
            send_now_tooltip: "tip".into(),
            own_turn: true,
        }),
        queue: vec![pb::QueuedPrompt { id: "q1".into(), preview: "next thing".into(), attachment_count: 0 }],
        queue_max: 10,
        queue_notice: "1 queued message was not sent: the turn failed.".into(),
        ..Default::default()
    };
    let state: SessionComposer = response.into();
    assert_eq!(state.enter, Enter::Queue);
    assert!(state.session.own_turn);
    assert_eq!(
        (state.session.vendor, state.session.state.as_str(), state.session.activity.as_str()),
        (Some(VendorKind::Agy), "running", "requesting")
    );
    assert_eq!((state.session.workspace_id.as_str(), state.session.permission_mode.as_str()), ("w1", "plan"));
    assert_eq!(
        (state.session.activity_label.as_str(), state.session.thinking_tokens_label.as_str()),
        ("Requesting…", "1,234 thinking tokens")
    );
    assert_eq!((state.session.root_name.as_str(), state.session.effort.as_str(), state.session.resumable), ("app", "high", true));
    assert!(state.session.closable);
    assert!(state.session.background_task_control);
    assert_eq!(state.session.task_background_label, "Background");
    assert_eq!(state.session.task_stop_label, "Stop");
    assert_eq!((state.session.send_now_label.as_str(), state.session.send_now_tooltip.as_str()), ("Send now", "tip"));
    assert_eq!(state.session.background_agents_label, "1 subagent running in the background");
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

#[test]
fn a_stopped_banner_keeps_the_hosts_words_and_whether_it_shows() {
    let state: SessionComposer = pb::GetComposerStateResponse {
        stopped: true,
        send_resumes: true,
        banner: Some(pb::StoppedBanner {
            title: "Session detached".into(),
            reason: "The host restarted while this session ran.".into(),
            next: "Send or Resume continues the same conversation.".into(),
            needs_banner: true,
            resuming_hint: "Resuming this session…".into(),
            ..Default::default()
        }),
        ..Default::default()
    }
    .into();
    assert!(state.notice.is_some(), "a stopped session carries its banner");
    let notice = state.notice.unwrap_or_default();
    assert!(notice.needs_banner);
    assert_eq!((notice.title.as_str(), notice.resuming_hint.as_str()), ("Session detached", "Resuming this session…"));
    assert!(SessionComposer::from(pb::GetComposerStateResponse::default()).notice.is_none());
}

#[test]
fn a_refusal_keeps_the_hosts_sentence_only_when_it_is_short_plain_text() {
    use crate::error::{HostError, MAX_USER_MESSAGE_BYTES};
    use crate::pb::host::ErrorDetail;
    let refusal = |text: &str| HostError {
        code: "failed_precondition".into(),
        detail: Some(ErrorDetail { code: "vendor.session_state".into(), user_message: text.into(), ..Default::default() }),
    };
    assert_eq!(
        refusal("This vendor cannot resume a session. Start a new session.").user_message(),
        Some("This vendor cannot resume a session. Start a new session.")
    );
    assert_eq!(refusal("").user_message(), None);
    assert_eq!(refusal(&"x".repeat(MAX_USER_MESSAGE_BYTES + 1)).user_message(), None, "too long");
    assert_eq!(refusal("red \u{1b}[31m text").user_message(), None, "a control character");
    assert_eq!(HostError { code: "internal".into(), detail: None }.user_message(), None);
}

#[tokio::test]
async fn a_refused_resume_sends_the_hosts_sentence_before_its_answer_and_nothing_when_it_sent_none() {
    use crate::composer_link::{refusal_line, ComposerUpdate};
    use crate::error::{HostError, LinkError};
    use crate::pb::host::ErrorDetail;
    use crate::worker::Updates;
    use crate::Update;
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let updates = Updates::new(tx);
    let detail = |text: &str| ErrorDetail { code: "vendor.session_state".into(), user_message: text.into(), ..Default::default() };
    let refused = |text: &str| -> Result<(), LinkError> {
        Err(LinkError::Refused(Box::new(HostError { code: "failed_precondition".into(), detail: Some(detail(text)) })))
    };
    refusal_line(&updates, "s1", &refused("Restart the Fugue host, then resume."));
    refusal_line(&updates, "s1", &refused(""));
    refusal_line(&updates, "s1", &Ok(()));
    let Ok(Update::Composer(ComposerUpdate::Line { session_id, text })) = rx.try_recv() else { panic!("a line is sent") };
    assert_eq!((session_id.as_str(), text.as_str()), ("s1", "Restart the Fugue host, then resume."));
    assert!(rx.try_recv().is_err(), "no line for a refusal without one, or for success");
}

#[test]
fn task_control_requests_fit_the_allowlist_and_refuse_oversized_bodies() {
    use crate::allowlist::{check, CallKind, BACKGROUND_SESSION_TASK, STOP_SESSION_TASK};
    let bg = pb::BackgroundSessionTaskRequest { command_id: "c1".into(), session_id: "s1".into(), tool_use_id: "tool-1".into() };
    let stop = pb::StopSessionTaskRequest { command_id: "c2".into(), session_id: "s1".into(), task_id: "task-1".into() };
    assert!(check(BACKGROUND_SESSION_TASK, CallKind::Unary, bg.encode_to_vec().len()).is_ok());
    assert!(check(STOP_SESSION_TASK, CallKind::Unary, stop.encode_to_vec().len()).is_ok());
    assert!(check(BACKGROUND_SESSION_TASK, CallKind::Unary, 1025).is_err());
    assert!(check(STOP_SESSION_TASK, CallKind::Unary, 1025).is_err());
    assert!(check(BACKGROUND_SESSION_TASK, CallKind::ServerStream, 0).is_err());
    assert!(check(STOP_SESSION_TASK, CallKind::ServerStream, 0).is_err());
}
