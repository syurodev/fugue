//! The approvals' state machine (FUG-416): stale reads, the per-session filter, one click in flight per card, the command id of a
//! retry, a card that goes away with the next read, and a question request as a read-only row.

use fugue_hostlink::pb::interaction as pb;
use fugue_hostlink::{AnswerSpec, ApprovalRequest, ApprovalsCommand, Pending, RpcFailure};

use std::time::{Duration, Instant};

use crate::approvals_model::{ApprovalsState, Phase};

fn wire(request_id: &str, session_id: &str, actions: &[(&str, &str, Option<&str>)]) -> pb::PendingRequest {
    pb::PendingRequest {
        request_id: request_id.into(),
        incarnation: "inc".into(),
        session_id: session_id.into(),
        card: Some(pb::ApprovalCard {
            kind: "confirm".into(),
            title: "Bash".into(),
            actions: actions
                .iter()
                .map(|(id, outcome, option)| pb::CardAction {
                    id: (*id).into(),
                    label: (*id).into(),
                    outcome: (*outcome).into(),
                    option_id: option.map(str::to_owned),
                    emphasis: "secondary".into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn confirm(request_id: &str, session_id: &str) -> ApprovalRequest {
    wire(
        request_id,
        session_id,
        &[("allow_once", "allowed", None), ("allow_session", "allowed_session", Some("o1")), ("deny", "denied", None)],
    )
    .into()
}

fn pending(requests: Vec<ApprovalRequest>) -> Result<Box<Pending>, RpcFailure> {
    Ok(Box::new(Pending { requests }))
}

fn failure(code: &str) -> RpcFailure {
    RpcFailure { code: code.into() }
}

fn loaded(requests: Vec<ApprovalRequest>) -> ApprovalsState {
    let mut state = ApprovalsState::default();
    assert_eq!(state.signal().len(), 1);
    state.on_pending(1, pending(requests));
    state
}

fn spec(command: Option<ApprovalsCommand>) -> AnswerSpec {
    match command {
        Some(ApprovalsCommand::Answer(spec)) => spec,
        other => panic!("an answer was expected, got {other:?}"),
    }
}

fn ids(state: &ApprovalsState, session: &str) -> Vec<String> {
    state.for_session(session).map(|e| e.request.request_id.clone()).collect()
}

#[test]
fn a_signal_reads_once_and_a_signal_during_a_read_asks_for_one_more_after_it() {
    let mut state = ApprovalsState::default();
    assert_eq!(state.signal().len(), 1);
    assert!(state.signal().is_empty() && state.signal().is_empty());
    let next = state.on_pending(1, pending(vec![]));
    assert_eq!(next.len(), 1, "the signals that came in during the read are one more read");
    assert!(state.on_pending(2, pending(vec![])).is_empty());
}

#[test]
fn an_older_read_never_overwrites_a_newer_one() {
    let mut state = ApprovalsState::default();
    state.signal();
    state.on_pending(5, pending(vec![confirm("new", "s1")]));
    state.signal();
    state.on_pending(3, pending(vec![confirm("old", "s1")]));
    assert_eq!(ids(&state, "s1"), ["new"]);
    state.signal();
    state.on_pending(6, pending(vec![]));
    assert!(state.is_empty());
}

#[test]
fn a_failed_read_keeps_the_cards_shown() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    state.signal();
    state.on_pending(2, Err(failure("unavailable")));
    assert_eq!(ids(&state, "s1"), ["r1"]);
}

#[test]
fn a_session_sees_only_its_own_requests() {
    let state = loaded(vec![confirm("a", "s1"), confirm("b", "s2"), confirm("c", "s1")]);
    assert_eq!(ids(&state, "s1"), ["a", "c"]);
    assert_eq!(ids(&state, "s2"), ["b"]);
    assert!(ids(&state, "s3").is_empty());
}

#[test]
fn a_click_sends_the_actions_outcome_and_option_id_unchanged_and_turns_every_button_off() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    let sent = spec(state.answer("r1", "allow_session", "cmd-1"));
    assert_eq!(
        (sent.command_id.as_str(), sent.request_id.as_str(), sent.incarnation.as_str(), sent.outcome.as_str(), sent.option_id.as_deref()),
        ("cmd-1", "r1", "inc", "allowed_session", Some("o1"))
    );
    let entry = state.for_session("s1").next().unwrap();
    assert!(entry.busy() && entry.phase == Phase::Inflight);
    for action in ["allow_once", "allow_session", "deny"] {
        assert!(state.answer("r1", action, "cmd-2").is_none(), "{action} while in flight");
    }
}

#[test]
fn an_unknown_card_or_action_sends_nothing() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    assert!(state.answer("nope", "allow_once", "c").is_none());
    assert!(state.answer("r1", "allow_always", "c").is_none());
    assert!(!state.for_session("s1").next().unwrap().busy());
}

#[test]
fn a_taken_answer_keeps_the_card_off_and_the_next_read_that_no_longer_lists_it_removes_it() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    state.answer("r1", "deny", "c");
    let reads = state.on_answered("r1", "c", 10, Ok(()));
    assert_eq!(reads.len(), 1, "a read follows at once");
    // A read that started before the answer came back may still list it: the card stays, off.
    state.on_pending(8, pending(vec![confirm("r1", "s1")]));
    let entry = state.for_session("s1").next().unwrap();
    assert!(entry.busy() && entry.phase == Phase::Answered { at: 10 });
    state.signal();
    state.on_pending(11, pending(vec![]));
    assert!(ids(&state, "s1").is_empty());
}

#[test]
fn a_read_after_the_answer_that_still_lists_the_request_opens_the_card_again() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    state.answer("r1", "deny", "c");
    state.on_answered("r1", "c", 10, Ok(()));
    state.on_pending(12, pending(vec![confirm("r1", "s1")]));
    assert!(!state.for_session("s1").next().unwrap().busy());
}

#[test]
fn a_lost_call_repeats_under_the_same_command_id_only_for_the_same_click() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    state.answer("r1", "allow_once", "cmd-1");
    state.on_answered("r1", "cmd-1", 5, Err(failure("deadline_exceeded")));
    let entry = state.for_session("s1").next().unwrap();
    assert!(!entry.busy() && entry.error.as_deref() == Some("deadline_exceeded"), "the host's code shows and the buttons are on");
    assert_eq!(spec(state.answer("r1", "allow_once", "cmd-2")).command_id, "cmd-1");
    // Lost again, then another action: that is a different answer and gets a new id.
    state.on_answered("r1", "cmd-1", 6, Err(failure("unavailable")));
    assert_eq!(spec(state.answer("r1", "deny", "cmd-3")).command_id, "cmd-3");
    // The one that was not repeated is forgotten: the retry belonged to the first click only.
    state.on_answered("r1", "cmd-3", 7, Err(failure("unavailable")));
    assert_eq!(spec(state.answer("r1", "deny", "cmd-4")).command_id, "cmd-3");
}

#[test]
fn a_click_after_a_final_error_is_a_new_call() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    state.answer("r1", "allow_once", "cmd-1");
    state.on_answered("r1", "cmd-1", 5, Err(failure("interaction.option_not_offered")));
    assert_eq!(spec(state.answer("r1", "allow_once", "cmd-2")).command_id, "cmd-2");
}

#[test]
fn a_click_that_a_reconnect_left_unanswered_repeats_under_its_id() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    state.answer("r1", "allow_once", "cmd-1");
    assert_eq!(state.reconnected().len(), 1);
    assert!(!state.for_session("s1").next().unwrap().busy());
    assert_eq!(spec(state.answer("r1", "allow_once", "cmd-2")).command_id, "cmd-1");
}

#[test]
fn what_the_client_holds_for_a_card_survives_a_read_that_still_lists_it() {
    let mut state = loaded(vec![confirm("r1", "s1"), confirm("r2", "s1")]);
    state.toggle_full("r2");
    state.answer("r1", "deny", "c");
    state.signal();
    state.on_pending(2, pending(vec![confirm("r2", "s1"), confirm("r1", "s1")]));
    let entries: Vec<_> = state.for_session("s1").map(|e| (e.request.request_id.clone(), e.busy(), e.expanded)).collect();
    assert_eq!(entries, [("r2".to_owned(), false, true), ("r1".to_owned(), true, false)]);
}

#[test]
fn an_answer_for_a_card_that_is_gone_is_ignored() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    state.answer("r1", "deny", "c");
    state.signal();
    state.on_pending(2, pending(vec![]));
    assert!(state.on_answered("r1", "c", 3, Ok(())).is_empty());
}

#[test]
fn a_question_request_is_a_read_only_row_with_no_button_to_press() {
    let question = pb::PendingRequest {
        request_id: "q1".into(),
        session_id: "s1".into(),
        card: Some(pb::ApprovalCard { prompt: "Which branch?".into(), ..Default::default() }),
        ..Default::default()
    };
    let mut state = loaded(vec![question.into()]);
    let entry = state.for_session("s1").next().unwrap();
    assert!(entry.request.is_read_only());
    assert!(entry.request.card.prompt.contains("Which branch?"));
    assert!(state.answer("q1", "allow_once", "c").is_none());
}

#[test]
fn a_late_reply_from_an_old_command_is_ignored_after_a_reconnect_and_a_new_click() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    state.answer("r1", "deny", "cmd-1");
    state.reconnected();
    // The retry of the same click reuses cmd-1; a click on another action is a new command.
    state.answer("r1", "allow_once", "cmd-2");
    assert!(state.on_answered("r1", "cmd-1", 9, Ok(())).is_empty(), "the old command's reply does not settle the new click");
    let entry = state.for_session("s1").next().unwrap();
    assert!(entry.phase == Phase::Inflight && entry.error.is_none());
}

#[test]
fn a_late_unavailable_does_not_turn_a_card_with_a_new_click_in_flight_back_on() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    state.answer("r1", "deny", "cmd-1");
    state.reconnected();
    state.answer("r1", "allow_once", "cmd-2");
    assert!(state.on_answered("r1", "cmd-1", 9, Err(failure("unavailable"))).is_empty());
    let entry = state.for_session("s1").next().unwrap();
    assert!(entry.busy() && entry.error.is_none());
    // The reply that is for the click in flight still counts.
    state.on_answered("r1", "cmd-2", 10, Ok(()));
    assert!(state.for_session("s1").next().unwrap().phase == Phase::Answered { at: 10 });
}

#[test]
fn a_reconnect_says_the_earlier_click_may_have_landed() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    state.answer("r1", "deny", "cmd-1");
    state.reconnected();
    let entry = state.for_session("s1").next().unwrap();
    assert!(!entry.busy() && entry.error.as_deref() == Some("unavailable"));
}

#[test]
fn a_retry_with_another_option_for_the_same_action_id_gets_a_new_command_id() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    state.answer("r1", "allow_session", "cmd-1");
    state.on_answered("r1", "cmd-1", 5, Err(failure("unavailable")));
    // The host listed the request again with a different option behind the same action id.
    state.signal();
    state.on_pending(6, pending(vec![wire("r1", "s1", &[("allow_session", "allowed_session", Some("o2"))]).into()]));
    let again = spec(state.answer("r1", "allow_session", "cmd-2"));
    assert_eq!((again.command_id.as_str(), again.option_id.as_deref()), ("cmd-2", Some("o2")));
}

#[test]
fn a_new_incarnation_is_a_new_card_and_forgets_what_the_old_one_held() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    state.toggle_full("r1");
    state.answer("r1", "deny", "cmd-1");
    state.on_answered("r1", "cmd-1", 5, Err(failure("unavailable")));
    state.signal();
    let mut next = wire("r1", "s1", &[("deny", "denied", None)]);
    next.incarnation = "inc-2".into();
    state.on_pending(6, pending(vec![next.into()]));
    let entry = state.for_session("s1").next().unwrap();
    assert!(!entry.expanded && entry.error.is_none() && !entry.busy());
    assert_eq!(spec(state.answer("r1", "deny", "cmd-2")).command_id, "cmd-2");
}

#[test]
fn a_read_that_changed_nothing_a_card_draws_reports_no_change() {
    let mut state = loaded(vec![confirm("r1", "s1")]);
    assert!(state.take_changed(), "the first read added the card");
    state.signal();
    state.on_pending(2, pending(vec![confirm("r1", "s1")]));
    assert!(!state.take_changed());
    state.signal();
    state.on_pending(3, pending(vec![]));
    assert!(state.take_changed());
}

#[test]
fn the_list_is_waited_for_until_it_answers_or_fails() {
    let mut state = ApprovalsState::default();
    assert!(!state.loaded() && !state.failed());
    state.signal();
    state.on_pending(1, Err(failure("unavailable")));
    assert!(!state.loaded() && state.failed() && state.take_changed());
    assert_eq!(state.retry().len(), 1);
    assert!(!state.failed());
    state.on_pending(2, pending(vec![]));
    assert!(state.loaded() && !state.failed());
    assert!(state.take_changed(), "an empty first list redraws, so the placeholder gives way");
}

#[test]
fn a_card_gained_or_lost_guards_every_card_of_its_session_and_no_other() {
    let t0 = Instant::now();
    let mut state = ApprovalsState::default();
    state.tick(t0);
    state.signal();
    state.on_pending(1, pending(vec![confirm("a", "s1"), confirm("x", "s2"), confirm("b", "s1")]));
    // "b", the lower card, is answered: "a" slides down into its place, though its place in the list did not change.
    state.tick(t0 + Duration::from_secs(1));
    state.signal();
    state.on_pending(2, pending(vec![confirm("a", "s1"), confirm("x", "s2")]));
    assert!(state.is_guarded("a") && !state.is_guarded("x"));
    assert!(state.answer("a", "deny", "c1").is_none());
    // A card that arrives below pushes "a" up.
    state.tick(t0 + Duration::from_secs(5));
    state.signal();
    state.on_pending(3, pending(vec![confirm("a", "s1"), confirm("x", "s2"), confirm("c", "s1")]));
    assert!(state.is_guarded("a") && state.is_guarded("c") && !state.is_guarded("x"));
}

#[test]
fn the_snapshot_of_a_card_that_leaves_keeps_what_it_shows_and_nothing_to_send_again() {
    let mut state = loaded(vec![confirm("a", "s1")]);
    state.answer("a", "deny", "c1");
    let kept = state.entry("a").unwrap().snapshot();
    assert_eq!((kept.request.request_id.as_str(), kept.phase), ("a", Phase::Inflight));
}
