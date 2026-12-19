//! Answering a question request (FUG-418): the host's rule per requirement, the secret answer, the command id of a retry, the
//! layout-shift click guard and that nothing typed outlives its use.

use std::time::{Duration, Instant};

use gpui::AppContext as _;

use fugue_hostlink::pb::interaction as pb;
use fugue_hostlink::{ApprovalRequest, ApprovalsCommand, Pending, RpcFailure, SecretReply, SecretScope, SecretText};

use crate::approvals_draft::SecretMode;
use crate::approvals_model::{ApprovalsState, Phase, MOVE_GUARD};

fn option(id: &str) -> pb::QuestionOption {
    pb::QuestionOption { id: id.into(), label: id.into(), ..Default::default() }
}

fn form(id: &str, requirement: &str, options: &[&str], multi: bool, accepts_text: bool) -> pb::QuestionForm {
    pb::QuestionForm {
        question_id: id.into(),
        requirement: requirement.into(),
        options: options.iter().map(|o| option(o)).collect(),
        multi_select: multi,
        accepts_text,
        max_text_bytes: 8,
        too_long_message: "too long".into(),
        ..Default::default()
    }
}

fn secret_form(id: &str, workspace: &str) -> pb::QuestionForm {
    pb::QuestionForm {
        question_id: id.into(),
        requirement: "secret".into(),
        secret: true,
        max_text_bytes: 8,
        secret_form: Some(pb::SecretForm { workspace_id: workspace.into(), ..Default::default() }),
        ..Default::default()
    }
}

fn question(request_id: &str, forms: Vec<pb::QuestionForm>) -> ApprovalRequest {
    pb::PendingRequest {
        request_id: request_id.into(),
        incarnation: "inc".into(),
        session_id: "s1".into(),
        card: Some(pb::ApprovalCard {
            kind: "question".into(),
            questions: forms,
            cancel_action: Some(pb::CardAction { id: "cancel".into(), outcome: "cancelled".into(), ..Default::default() }),
            ..Default::default()
        }),
        ..Default::default()
    }
    .into()
}

fn loaded(requests: Vec<ApprovalRequest>) -> ApprovalsState {
    let mut state = ApprovalsState::default();
    state.signal();
    state.on_pending(1, Ok(Box::new(Pending { requests })));
    state
}

fn never(_: &str) -> SecretText {
    SecretText::new("typed".into())
}

fn all(_: &str) -> bool {
    true
}

fn can(state: &ApprovalsState, id: &str) -> bool {
    state.entry(id).is_some_and(|e| e.draft.can_submit(&e.request.card.questions, &all))
}

fn failure(code: &str) -> RpcFailure {
    RpcFailure { code: code.into() }
}

#[test]
fn each_requirement_enables_submit_exactly_as_the_host_says() {
    let cases: [(&str, &[&str], bool); 4] = [
        ("option_or_text", &["a", "b"], false),
        ("options_or_text", &["a", "b"], true),
        ("option", &["a", "b"], false),
        ("options", &["a", "b"], true),
    ];
    for (requirement, options, multi) in cases {
        let mut state = loaded(vec![question("q", vec![form("1", requirement, options, multi, requirement.ends_with("text"))])]);
        assert!(!can(&state, "q"), "{requirement}: nothing chosen");
        state.draft_mut("q").unwrap().toggle_option("1", "a", multi);
        assert!(can(&state, "q"), "{requirement}: one option");
        state.draft_mut("q").unwrap().toggle_option("1", "b", multi);
        assert!(can(&state, "q"), "{requirement}: a single choice swaps its option, a multi one holds both");
    }
    // "Exactly one" is the host's rule even if a form lets two be chosen.
    let mut state = loaded(vec![question("q", vec![form("1", "option", &["a", "b"], true, false)])]);
    state.draft_mut("q").unwrap().toggle_option("1", "a", true);
    state.draft_mut("q").unwrap().toggle_option("1", "b", true);
    assert!(!can(&state, "q"));
}

#[test]
fn text_rules_count_bytes_and_a_text_over_the_limit_blocks_whatever_else_is_chosen() {
    let mut state = loaded(vec![question("q", vec![form("1", "option_or_text", &["a"], false, true)])]);
    state.draft_mut("q").unwrap().set_text("1", "12345678".into());
    assert!(can(&state, "q"), "8 bytes is at the limit");
    // Three characters of three bytes each: 9 bytes, over the limit of 8, though only 3 characters.
    state.draft_mut("q").unwrap().set_text("1", "\u{20AC}\u{20AC}\u{20AC}".into());
    assert!(!can(&state, "q"));
    state.draft_mut("q").unwrap().toggle_option("1", "a", false);
    assert!(!can(&state, "q"), "an option does not make an over-long text valid");
    let e = state.entry("q").unwrap();
    assert!(crate::approvals_draft::too_long(&e.request.card.questions[0], e.draft.get("1").unwrap()));
}

#[test]
fn a_text_question_needs_text_and_an_unanswerable_or_unknown_one_can_never_be_submitted() {
    let mut state = loaded(vec![question("q", vec![form("1", "text", &[], false, true)])]);
    assert!(!can(&state, "q"));
    state.draft_mut("q").unwrap().set_text("1", "x".into());
    assert!(can(&state, "q"));
    for requirement in ["unanswerable", "a_rule_from_the_future"] {
        let state = loaded(vec![question("u", vec![form("1", requirement, &[], false, false)])]);
        assert!(!can(&state, "u"), "{requirement}");
    }
}

#[test]
fn every_question_of_a_request_must_hold_and_options_are_sent_in_the_forms_order() {
    let mut state =
        loaded(vec![question("q", vec![form("1", "options", &["a", "b", "c"], true, false), form("2", "text", &[], false, true)])]);
    state.draft_mut("q").unwrap().toggle_option("1", "c", true);
    state.draft_mut("q").unwrap().toggle_option("1", "a", true);
    assert!(!can(&state, "q"), "the second question is empty");
    state.draft_mut("q").unwrap().set_text("2", "why".into());
    let Some(ApprovalsCommand::AnswerQuestions(spec)) = state.submit("q", "c1", &all, never) else { panic!("an answer") };
    assert_eq!(spec.replies[0].option_ids, ["a", "c"]);
    assert_eq!((spec.replies[1].text.as_str(), spec.replies[1].option_ids.len()), ("why", 0));
}

#[test]
fn a_secret_answer_is_a_saved_id_or_a_typed_value_with_its_save_rules() {
    let mut state = loaded(vec![question("q", vec![secret_form("1", "ws")])]);
    assert!(!can(&state, "q"));
    // Typed value: needs a length; saving needs a name once trimmed; over the limit blocks.
    let d = state.draft_mut("q").unwrap();
    d.set_secret_len("1", 3);
    assert!(can(&state, "q"));
    state.draft_mut("q").unwrap().set_save("1", true);
    assert!(!can(&state, "q"), "save with no name");
    state.draft_mut("q").unwrap().set_save_name("1", "  API  ".into());
    assert!(can(&state, "q"));
    state.draft_mut("q").unwrap().set_secret_len("1", 9);
    assert!(!can(&state, "q"), "9 bytes over the limit of 8");
    state.draft_mut("q").unwrap().set_secret_len("1", 4);
    let e = state.entry("q").unwrap();
    let form = e.request.card.questions[0].clone();
    state.draft_mut("q").unwrap().set_save_scope(&form, SecretScope::Workspace);
    let Some(ApprovalsCommand::AnswerQuestions(spec)) = state.submit("q", "c1", &all, never) else { panic!("an answer") };
    let Some(SecretReply::Direct { save: Some(save), .. }) = &spec.replies[0].secret else { panic!("a typed value to save") };
    assert_eq!((save.name.as_str(), save.scope, save.scope_id.as_str()), ("API", SecretScope::Workspace, "ws"));
}

#[test]
fn a_saved_secret_must_still_be_offered_and_the_workspace_scope_needs_a_workspace() {
    let mut state = loaded(vec![question("q", vec![secret_form("1", "")])]);
    let form = state.entry("q").unwrap().request.card.questions[0].clone();
    state.draft_mut("q").unwrap().set_save_scope(&form, SecretScope::Workspace);
    assert_eq!(state.entry("q").unwrap().draft.get("1").unwrap().save_scope, SecretScope::Global, "no workspace id: scope stays global");
    let d = state.draft_mut("q").unwrap();
    d.set_mode("1", SecretMode::Saved);
    d.pick("1", Some("sec-1".into()));
    let e = state.entry("q").unwrap();
    assert!(e.draft.can_submit(&e.request.card.questions, &|id| id == "sec-1"));
    assert!(!e.draft.can_submit(&e.request.card.questions, &|_| false), "the pick is no longer listed");
    let Some(ApprovalsCommand::AnswerQuestions(spec)) = state.submit("q", "c1", &|id| id == "sec-1", |_| panic!("no value is read")) else {
        panic!("an answer")
    };
    assert!(matches!(&spec.replies[0].secret, Some(SecretReply::Saved { secret_id }) if secret_id == "sec-1"));
}

#[test]
fn a_typed_secret_is_forgotten_on_submit_and_a_failed_answer_needs_it_typed_again_under_a_new_command_id() {
    let mut state = loaded(vec![question("q", vec![secret_form("1", "ws")])]);
    state.draft_mut("q").unwrap().set_secret_len("1", 3);
    assert!(state.submit("q", "c1", &all, never).is_some());
    assert_eq!(state.entry("q").unwrap().draft.get("1").unwrap().secret_len, 0, "forgotten at once");
    assert!(state.on_answered("q", "c1", 5, Err(failure("unavailable"))).len() == 1);
    assert!(!state.entry("q").unwrap().busy());
    assert!(state.submit("q", "c2", &all, never).is_none(), "the value is gone: it must be typed again");
    state.draft_mut("q").unwrap().set_secret_len("1", 3);
    let Some(ApprovalsCommand::AnswerQuestions(spec)) = state.submit("q", "c3", &all, never) else { panic!("an answer") };
    assert_eq!(spec.command_id, "c3", "an answer with a typed value is never repeated under the old id");
}

#[gpui::test]
fn the_vault_locking_drops_values_picks_and_save_requests(cx: &mut gpui::TestAppContext) {
    let store = cx.new(|_| crate::ApprovalsStore::new(None));
    store.update(cx, |s, cx| {
        let request = question("q", vec![secret_form("1", "ws")]);
        s.apply(fugue_hostlink::ApprovalsUpdate::Pending { seq: 1, result: Ok(Box::new(Pending { requests: vec![request] })) }, cx);
        s.edit_draft(
            "q",
            |d| {
                d.set_secret_len("1", 3);
                d.set_save("1", true);
                d.pick("1", Some("s".into()));
            },
            cx,
        );
        s.vault_locked(cx);
    });
    store.read_with(cx, |s, _| {
        let d = s.state().entry("q").and_then(|e| e.draft.get("1")).cloned().unwrap_or_default();
        assert_eq!((d.secret_len, d.save, d.picked.clone()), (0, false, None));
    });
}

#[test]
fn a_retry_reuses_the_command_id_only_when_the_whole_answer_matches() {
    let mut state = loaded(vec![question("q", vec![form("1", "text", &[], false, true)])]);
    state.draft_mut("q").unwrap().set_text("1", "a".into());
    assert!(state.submit("q", "c1", &all, never).is_some());
    state.on_answered("q", "c1", 5, Err(failure("deadline_exceeded")));
    // The same text repeats under the same id.
    let Some(ApprovalsCommand::AnswerQuestions(same)) = state.submit("q", "c2", &all, never) else { panic!("an answer") };
    assert_eq!(same.command_id, "c1");
    state.on_answered("q", "c1", 6, Err(failure("deadline_exceeded")));
    // Another text is another answer: a new id.
    state.draft_mut("q").unwrap().set_text("1", "b".into());
    let Some(ApprovalsCommand::AnswerQuestions(other)) = state.submit("q", "c3", &all, never) else { panic!("an answer") };
    assert_eq!(other.command_id, "c3");
}

#[test]
fn the_cancel_action_answers_with_its_own_outcome_and_a_reply_to_another_command_is_ignored() {
    let mut state = loaded(vec![question("q", vec![form("1", "text", &[], false, true)])]);
    let Some(ApprovalsCommand::Answer(spec)) = state.answer("q", "cancel", "c1") else { panic!("a cancel") };
    assert_eq!((spec.outcome.as_str(), spec.option_id), ("cancelled", None));
    assert!(state.on_answered("q", "other", 5, Ok(())).is_empty());
    assert_eq!(state.entry("q").unwrap().phase, Phase::Inflight);
}

fn read(state: &mut ApprovalsState, seq: u64, ids: &[&str]) {
    state.signal();
    state.on_pending(seq, Ok(Box::new(Pending { requests: ids.iter().map(|id| question(id, vec![])).collect() })));
}

#[test]
fn a_card_that_moved_ignores_clicks_for_a_moment_and_the_first_lists_cards_are_not_guarded() {
    let t0 = Instant::now();
    let mut state = ApprovalsState::default();
    state.tick(t0);
    read(&mut state, 1, &["a", "b"]);
    assert!(!state.is_guarded("a") && !state.is_guarded("b"), "the first list is not a move");
    // "a" is answered elsewhere and goes: "b" moves up.
    state.tick(t0 + Duration::from_secs(1));
    read(&mut state, 2, &["b"]);
    assert!(state.is_guarded("b"));
    assert!(state.answer("b", "cancel", "c1").is_none(), "the click lands while the card is still moving");
    state.tick(t0 + Duration::from_secs(1) + MOVE_GUARD);
    assert!(!state.is_guarded("b"));
    assert!(state.answer("b", "cancel", "c2").is_some());
}

#[test]
fn a_new_card_that_lands_where_an_answered_one_was_is_guarded() {
    let t0 = Instant::now();
    let mut state = ApprovalsState::default();
    state.tick(t0);
    read(&mut state, 1, &["a"]);
    assert!(state.answer("a", "cancel", "c1").is_some());
    state.on_answered("a", "c1", 5, Ok(()));
    state.tick(t0 + Duration::from_secs(2));
    read(&mut state, 6, &[]);
    // The agent's next request arrives at the same place; a second click aimed at "a" must not answer it.
    state.tick(t0 + Duration::from_secs(3));
    read(&mut state, 7, &["b"]);
    assert!(state.is_guarded("b"));
    assert!(state.answer("b", "cancel", "c2").is_none());
    state.tick(t0 + Duration::from_secs(3) + MOVE_GUARD);
    assert!(state.answer("b", "cancel", "c3").is_some());
}

#[test]
fn a_change_above_a_card_guards_it_and_so_does_an_error_line_that_makes_a_card_above_taller() {
    let t0 = Instant::now();
    let mut state = ApprovalsState::default();
    state.tick(t0);
    read(&mut state, 1, &["a", "b", "c"]);
    // "b" is listed with other content (a different height): it and "c" are guarded, "a" is not.
    state.tick(t0 + Duration::from_secs(1));
    state.signal();
    let mut changed = question("b", vec![]);
    changed.card.prompt = "a longer prompt".into();
    state.on_pending(2, Ok(Box::new(Pending { requests: vec![question("a", vec![]), changed, question("c", vec![])] })));
    assert!((state.is_guarded("b"), state.is_guarded("c"), state.is_guarded("a")) == (true, true, false));
    // Later, "a" fails with an error line: the cards after it move down.
    state.tick(t0 + Duration::from_secs(5));
    assert!(state.answer("a", "cancel", "c1").is_some());
    state.on_answered("a", "c1", 9, Err(failure("interaction.option_not_offered")));
    assert!((state.is_guarded("b"), state.is_guarded("c"), state.is_guarded("a")) == (true, true, false));
}

#[test]
fn submit_is_guarded_like_a_click() {
    let t0 = Instant::now();
    let mut state = ApprovalsState::default();
    state.tick(t0);
    read(&mut state, 1, &["x"]);
    state.signal();
    state.on_pending(
        2,
        Ok(Box::new(Pending { requests: vec![question("q", vec![form("1", "text", &[], false, true)]), question("x", vec![])] })),
    );
    state.draft_mut("q").unwrap().set_text("1", "hi".into());
    assert!(state.submit("q", "c1", &all, never).is_none(), "a new card ignores a submit at first");
    state.tick(t0 + MOVE_GUARD);
    assert!(state.submit("q", "c1", &all, never).is_some());
}

#[test]
fn a_new_set_of_questions_starts_a_new_draft() {
    let mut state = loaded(vec![question("q", vec![form("1", "text", &[], false, true)])]);
    state.draft_mut("q").unwrap().set_text("1", "kept".into());
    state.signal();
    state.on_pending(2, Ok(Box::new(Pending { requests: vec![question("q", vec![form("1", "text", &[], false, true)])] })));
    assert_eq!(state.entry("q").unwrap().draft.get("1").unwrap().text, "kept", "the same form keeps what was typed");
    state.signal();
    state.on_pending(3, Ok(Box::new(Pending { requests: vec![question("q", vec![form("2", "text", &[], false, true)])] })));
    assert!(state.entry("q").unwrap().draft.get("1").is_none());
}
