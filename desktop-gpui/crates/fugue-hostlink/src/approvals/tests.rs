//! Decoding of a pending request, the rule for what "Show full" shows, the redacted `Debug` and the size of the worst answer.

use prost::Message;

use super::*;
use crate::allowlist::{check, CallKind, ANSWER, LIST_PENDING};
use crate::envelope::MAX_MESSAGE_BYTES;

fn preview(full_input: &str) -> pb::CardPreview {
    pb::CardPreview { text: "ls".into(), language: "sh".into(), full_input: full_input.into(), ..Default::default() }
}

#[test]
fn the_full_input_is_the_hosts_own_text_when_it_sent_one() {
    assert_eq!(full_input_of(&preview("whole"), "raw detail"), Some("whole".to_owned()));
    assert_eq!(full_input_of(&preview(""), "raw detail"), None, "text is already the whole input");
}

#[test]
fn detail_is_shown_only_when_the_host_says_it_is_the_full_input() {
    let is_detail = pb::CardPreview { full_input_is_detail: true, ..preview("") };
    assert_eq!(full_input_of(&is_detail, "{\"command\":\"ls\"}"), Some("{\"command\":\"ls\"}".to_owned()));
    assert_eq!(full_input_of(&is_detail, ""), None);
}

#[test]
fn a_dropped_full_input_never_falls_back_to_the_raw_detail() {
    for (is_detail, hidden) in [(false, true), (false, false), (true, true), (true, false)] {
        let omitted =
            pb::CardPreview { full_input_omitted: true, full_input_is_detail: is_detail, has_hidden_characters: hidden, ..preview("") };
        assert_eq!(full_input_of(&omitted, "raw \u{202e} detail"), None, "is_detail={is_detail} hidden={hidden}");
    }
}

fn confirm() -> pb::PendingRequest {
    pb::PendingRequest {
        request_id: "r1".into(),
        incarnation: "inc".into(),
        session_id: "s1".into(),
        summary: "RAW SUMMARY".into(),
        detail: "RAW DETAIL".into(),
        card: Some(pb::ApprovalCard {
            kind: "confirm".into(),
            title: "Bash".into(),
            summary: "Command: ls".into(),
            worker_label: "agy worker 1234abcd".into(),
            risk: Some(pb::CardRisk { level: "high".into(), careful: true, label: "High risk".into(), tone: "danger".into() }),
            actions: vec![
                pb::CardAction {
                    id: "allow_once".into(),
                    label: "Allow once".into(),
                    outcome: "allowed".into(),
                    emphasis: "primary".into(),
                    ..Default::default()
                },
                pb::CardAction {
                    id: "allow_session".into(),
                    label: "Allow for session".into(),
                    outcome: "allowed_session".into(),
                    option_id: Some("opt-7".into()),
                    emphasis: "bordered".into(),
                    explanation: "Commands in this folder".into(),
                },
                pb::CardAction {
                    id: "deny".into(),
                    label: "Deny".into(),
                    outcome: "denied".into(),
                    emphasis: "danger".into(),
                    ..Default::default()
                },
            ],
            preview: Some(pb::CardPreview { hidden_field_count: 2, text_truncated: true, ..preview("full") }),
            has_hidden_characters: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[test]
fn a_request_keeps_what_a_card_draws_and_an_answer_sends_and_nothing_raw() {
    let request = Request::from(confirm());
    assert_eq!((request.request_id.as_str(), request.incarnation.as_str(), request.session_id.as_str()), ("r1", "inc", "s1"));
    let c = &request.card;
    assert_eq!((&*c.title, &*c.summary, &*c.worker_label), (&*ltr("Bash"), &*ltr("Command: ls"), &*ltr("agy worker 1234abcd")));
    assert_eq!((c.risk.tone, c.risk.careful, &*c.risk.label), (RiskTone::Danger, true, &*ltr("High risk")));
    let ids: Vec<_> = c.actions.iter().map(|a| (a.id.as_str(), a.emphasis)).collect();
    assert_eq!(ids, [("allow_once", Emphasis::Primary), ("allow_session", Emphasis::Bordered), ("deny", Emphasis::Danger)]);
    assert_eq!(c.actions[1].option_id.as_deref(), Some("opt-7"));
    assert_eq!(c.actions[1].explanation, ltr("Commands in this folder"));
    assert!(c.has_hidden_characters && c.preview.text_truncated && c.preview.hidden_field_count == 2);
    assert_eq!(c.preview.full.as_deref(), Some(&*ltr("full")));
    assert!(!request.is_read_only());
}

#[test]
fn a_question_request_has_no_actions_and_is_read_only() {
    let question =
        pb::PendingRequest { card: Some(pb::ApprovalCard { prompt: "Which branch?".into(), ..Default::default() }), ..Default::default() };
    let request = Request::from(question);
    assert!(request.is_read_only());
    assert_eq!(request.card.prompt, ltr("Which branch?"));
}

#[test]
fn an_unknown_tone_or_emphasis_draws_calmly() {
    assert_eq!((tone("purple"), emphasis("loud")), (RiskTone::Info, Emphasis::Secondary));
}

#[test]
fn nothing_a_card_holds_is_in_the_debug_text() {
    let request = Request::from(confirm());
    let pending = Pending { requests: vec![request.clone()] };
    let answer =
        AnswerSpec { command_id: "c".into(), incarnation: "i".into(), request_id: "r1".into(), outcome: "allowed".into(), option_id: None };
    let mut wire = confirm();
    wire.detail = "SECRET DETAIL".into();
    let raw = pb::ListPendingResponse { requests: vec![wire.clone()], sequence: 3 };
    let all = [
        format!("{request:?}"),
        format!("{pending:?}"),
        format!("{answer:?}"),
        format!("{wire:?}"),
        format!("{raw:?}"),
        format!("{:?}", wire.card),
    ];
    for text in all {
        for word in ["SECRET", "RAW", "Command: ls", "full", "Bash"] {
            assert!(!text.contains(word), "{word} in {text}");
        }
    }
}

#[test]
fn an_answer_request_carries_the_actions_outcome_and_option_id_and_no_text() {
    let request = pb::AnswerRequest {
        command_id: "c".repeat(36),
        incarnation: "i".repeat(36),
        request_id: "r".repeat(256),
        outcome: "answered".into(),
        option_id: Some("o".repeat(256)),
        text: None,
        answers: Vec::new(),
    };
    let len = request.encode_to_vec().len();
    assert!(check(ANSWER, CallKind::Unary, len).is_ok(), "{len} bytes");
    assert!(check(LIST_PENDING, CallKind::Unary, pb::ListPendingRequest {}.encode_to_vec().len()).is_ok());
}

#[test]
fn the_worst_list_pending_answer_is_taken_by_the_read_path_and_decodes() {
    // The host keeps the answer under ~29 MiB: a few requests hold a 256 KiB full input each and the rest drop it. Build
    // one of about that size and check it is under the cap the transport reads with, and still decodes whole.
    let mut requests = Vec::new();
    let mut size = 0;
    while size < 29 * 1024 * 1024 {
        let mut request = confirm();
        let (text, full) = ("t".repeat(8192), "f".repeat(256 * 1024));
        request.detail = full.clone();
        request.card = request.card.map(|mut c| {
            c.preview = Some(pb::CardPreview { text, full_input: full, ..Default::default() });
            c
        });
        size += request.encoded_len() + 3;
        requests.push(request);
    }
    let count = requests.len();
    let wire = pb::ListPendingResponse { requests, sequence: 9 }.encode_to_vec();
    assert!(wire.len() <= MAX_MESSAGE_BYTES, "{} bytes", wire.len());
    let decoded = pb::ListPendingResponse::decode(wire.as_slice()).unwrap();
    assert_eq!(Pending::from(decoded).requests.len(), count);
}

#[test]
fn ltr_wraps_every_line_in_lrm_lro_pdf_and_keeps_empty_lines_empty() {
    assert_eq!(&*ltr("mv a b"), "\u{200E}\u{202D}mv a b\u{202C}");
    assert_eq!(&*ltr("one\n\ntwo"), "\u{200E}\u{202D}one\u{202C}\n\n\u{200E}\u{202D}two\u{202C}");
    assert_eq!(&*ltr(""), "");
    assert_eq!(&*ltr("a\n"), "\u{200E}\u{202D}a\u{202C}\n");
}

#[test]
fn ltr_writes_controls_in_the_text_as_visible_escapes_so_none_can_end_the_override_early() {
    let out = ltr("a\u{202C}b\u{202E}c\u{2067}d\u{2069}");
    assert_eq!(&*out, "\u{200E}\u{202D}a\\u{202C}b\\u{202E}c\\u{2067}d\\u{2069}\u{202C}");
    assert_eq!(out.matches('\u{202C}').count(), 1);
}

#[test]
fn a_cut_host_text_ends_with_an_ellipsis_inside_the_override() {
    let cut = pb::PendingRequest {
        card: Some(pb::ApprovalCard { summary: "ls".into(), summary_truncated: true, ..Default::default() }),
        ..Default::default()
    };
    assert_eq!(&*Request::from(cut).card.summary, "\u{200E}\u{202D}ls\u{2026}\u{202C}");
}

#[test]
fn the_rtl_flag_is_decoded_next_to_the_hidden_characters_flag() {
    let mk = |rtl| pb::PendingRequest {
        card: Some(pb::ApprovalCard { preview: Some(preview("mv \\u{5D0}")), has_rtl_characters: rtl, ..Default::default() }),
        ..Default::default()
    };
    let (on, off) = (Request::from(mk(true)), Request::from(mk(false)));
    assert!(on.card.has_rtl_characters && !on.card.has_hidden_characters);
    assert!(!off.card.has_rtl_characters);
}

#[test]
fn mixed_script_and_wording_fields_are_decoded() {
    let wire = pb::PendingRequest {
        card: Some(pb::ApprovalCard {
            mixed_script: true,
            answering_label: "Answering\u{2026}".into(),
            team_proposal_note: "Team proposals are not answered in the Inbox yet.".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let req = Request::from(wire);
    assert!(req.card.mixed_script);
    assert!(req.card.answering_label.contains("Answering\u{2026}"));
    assert!(req.card.team_proposal_note.contains("Team proposals are not answered in the Inbox yet."));
}

#[test]
fn only_a_denial_of_claude_carries_a_text() {
    let sent = |option: Option<&str>| {
        let spec = AnswerSpec {
            command_id: "c".into(),
            incarnation: "i".into(),
            request_id: "r".into(),
            outcome: "answered".into(),
            option_id: option.map(str::to_owned),
        };
        let request = spec.into_request();
        assert_eq!((request.outcome.as_str(), request.option_id.as_deref()), ("answered", option));
        request.text.unwrap_or_default()
    };
    assert!(!sent(Some("deny")).trim().is_empty());
    for option in [Some("allow"), Some("allow_session"), Some("decline"), None] {
        assert_eq!(sent(option), "");
    }
}
