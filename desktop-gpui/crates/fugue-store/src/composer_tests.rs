//! The composer state's transitions as plain tests: send, steer or queue as the host says, the text kept on a failure and
//! cleared only on accept, one write in flight, queued cancel, a draft's start, stale answers.

use fugue_hostlink::{
    Choice, ComposerCommand, Draft, Enter, Level, Mode, ModeChip, ModelGroup, ModelRow, RpcFailure, SessionComposer, SessionInfo, Started,
    VendorKind, MAX_PROMPT_BYTES,
};

use crate::composer_model::{Action, ComposerState, Op, Target};

pub(crate) fn failure(code: &str) -> RpcFailure {
    RpcFailure { code: code.into() }
}

pub(crate) fn info(state: &str, activity: &str) -> SessionInfo {
    SessionInfo {
        vendor: Some(VendorKind::Claude),
        state: state.into(),
        activity: activity.into(),
        model: "sonnet".into(),
        workspace_id: "w1".into(),
        permission_mode: "default".into(),
        root_name: "app".into(),
        effort: "high".into(),
        resumable: true,
        closable: false,
        ..Default::default()
    }
}

/// A started session whose first send went under the id `start_id` gives it.
pub(crate) fn started(session: &str, start_id: &str, sent: Result<(), RpcFailure>) -> Started {
    Started { session_id: session.into(), send_id: fugue_hostlink::start_send_id(start_id), sent, said: None }
}

pub(crate) fn host() -> SessionComposer {
    SessionComposer {
        modes: vec![Mode { id: "plan".into(), label: "Plan".into(), auto_approves: false }],
        mode_chip: ModeChip { label: "Default".into(), ..ModeChip::default() },
        ..SessionComposer::default()
    }
}

/// What a host answers for a session in `state`: a stand-in for the host's rule, which the client never applies itself.
pub(crate) fn host_in(state: &str, activity: &str) -> SessionComposer {
    let enter = match state {
        "ready" => Enter::Send,
        "running" => Enter::Steer,
        _ => Enter::Blocked,
    };
    let blocked_reason = if enter == Enter::Blocked { "The host's reason".to_owned() } else { String::new() };
    SessionComposer { enter, blocked_reason, session: info(state, activity), ..host() }
}

/// A state showing session `s1` with its composer state answered.
pub(crate) fn open(state: &str, activity: &str) -> ComposerState {
    open_with(host_in(state, activity))
}

pub(crate) fn open_with(answer: SessionComposer) -> ComposerState {
    let mut c = ComposerState::default();
    let (restored, reads) = c.show(Target::Session("s1".into()), None, "");
    assert_eq!(restored.as_deref(), Some(""));
    assert!(matches!(reads.as_slice(), [ComposerCommand::ReadSession { .. }]));
    c.on_state(1, "s1", Ok(answer));
    c
}

pub(crate) fn draft(blocked: bool) -> Draft {
    Draft {
        choice: Choice {
            vendor: Some(VendorKind::Claude),
            model: "m1".into(),
            workspace_id: "w1".into(),
            root_name: "app".into(),
            ..Choice::default()
        },
        send_blocked: blocked,
        send_hint: if blocked { "no folder".into() } else { String::new() },
        groups: vec![ModelGroup {
            vendor: VendorKind::Claude,
            title: "Claude".into(),
            reason: String::new(),
            rows: vec![
                ModelRow { is_default: true, id: String::new(), label: "Default".into(), sub: String::new(), checked: false },
                ModelRow { is_default: false, id: "m1".into(), label: "M1".into(), sub: String::new(), checked: true },
            ],
            more: vec![],
            loading: false,
        }],
        effort_supported: true,
        effort_options: vec![Level { id: String::new(), label: "Auto".into() }, Level { id: "high".into(), label: "High".into() }],
        ..Draft::default()
    }
}

pub(crate) fn open_draft(blocked: bool) -> ComposerState {
    let mut c = ComposerState::default();
    let (_, reads) = c.show(Target::Draft("w1".into()), None, "");
    assert!(matches!(reads.as_slice(), [ComposerCommand::ReadDraft { choice: None, .. }]));
    c.on_draft(1, "w1", Ok(Box::new(draft(blocked))));
    c
}

#[test]
fn enter_does_what_the_host_says_and_nothing_else() {
    assert_eq!(open("ready", "").action(), Some(Action::Send));
    assert_eq!(open("running", "").action(), Some(Action::Steer));
    // The state and the vendor do not matter: only the host's action does.
    let queue = SessionComposer { enter: Enter::Queue, session: info("running", ""), ..host() };
    assert_eq!(
        open_with(SessionComposer { session: SessionInfo { vendor: Some(VendorKind::Agy), ..queue.session.clone() }, ..queue.clone() })
            .action(),
        Some(Action::Queue)
    );
    assert_eq!(open_with(SessionComposer { enter: Enter::Send, session: info("running", ""), ..host() }).action(), Some(Action::Send));
    assert_eq!(open_with(SessionComposer { enter: Enter::Blocked, session: info("ready", ""), ..host() }).action(), None);
    let mut c = open("running", "");
    assert!(matches!(c.submit("more", "id1"), Some(ComposerCommand::Steer { session_id, .. }) if session_id == "s1"));
    let mut c = open("ready", "");
    assert!(matches!(c.submit("hello", "id1"), Some(ComposerCommand::Send { session_id, .. }) if session_id == "s1"));
}

#[test]
fn nothing_sends_before_the_host_has_answered_or_when_it_says_the_composer_is_locked() {
    let mut c = ComposerState::default();
    c.show(Target::Session("s1".into()), None, "");
    assert_eq!(c.action(), None, "not read yet");
    assert!(c.submit("hi", "id").is_none());
    c.on_state(2, "s1", Ok(SessionComposer { stopped: true, send_resumes: false, locked_text: "Follows its lead".into(), ..host() }));
    assert_eq!(c.action(), None);
    assert_eq!(c.locked_text(), Some("Follows its lead"));
    // A stopped session that Send resumes still sends, and says nothing.
    c.on_state(3, "s1", Ok(SessionComposer { stopped: true, send_resumes: true, enter: Enter::Send, ..host() }));
    assert_eq!((c.action(), c.locked_text()), (Some(Action::Send), None));
}

#[test]
fn text_is_kept_when_the_host_refuses_and_cleared_only_when_it_accepts() {
    let mut c = open("ready", "");
    let Some(ComposerCommand::Send { command_id, .. }) = c.submit("hello", "id1") else { panic!("no send") };
    assert_eq!(command_id, "id1");
    let refused = c.on_written(Op::Send, "s1", Err(failure("vendor.capacity")));
    assert!(refused.clear.is_none(), "a refusal never empties the input");
    assert_eq!(c.error(), Some("vendor.capacity"));
    assert!(!c.busy());
    let accepted = c.on_written_after_retry();
    assert_eq!(accepted.clear, Some(("s1".to_owned(), "hello".to_owned())));
    assert_eq!(c.error(), None);
}

impl ComposerState {
    /// A second try that the host accepts.
    fn on_written_after_retry(&mut self) -> crate::composer_model::Effect {
        assert!(self.submit("hello", "id2").is_some());
        self.on_written(Op::Send, "s1", Ok(()))
    }
}

#[test]
fn while_a_write_is_in_flight_every_other_write_is_refused() {
    let mut c = open("running", "queued");
    assert!(c.submit("one", "a").is_some());
    assert!(c.busy() && c.busy_with(Op::Steer));
    assert!(c.submit("two", "b").is_none(), "send is disabled");
    assert!(c.cancel_queued("d").is_none(), "cancel is disabled");
    assert!(c.set_mode("plan", "e").is_none(), "the mode chip is disabled");
    assert!(c.interrupt("c").is_some(), "stop is not held by a text write");
    c.on_written(Op::Steer, "s1", Ok(()));
    assert!(c.busy() && c.set_mode("plan", "f").is_none(), "a stop in flight holds the other writes");
    c.on_written(Op::Interrupt, "s1", Ok(()));
    assert!(!c.busy());
}

#[test]
fn an_answer_for_another_write_does_not_free_the_one_in_flight() {
    let mut c = open("ready", "");
    assert!(c.submit("one", "a").is_some());
    c.on_written(Op::Interrupt, "s1", Ok(()));
    assert!(c.busy(), "a stop answer is not the send's");
    c.on_written(Op::Send, "other", Ok(()));
    assert!(c.busy(), "another session's answer is not this one's");
}

#[test]
fn stop_is_offered_only_while_a_turn_works_and_cancel_only_while_queued() {
    let mut ready = open("ready", "");
    assert!(!ready.working() && ready.interrupt("a").is_none());
    let mut queued = open("running", "queued");
    assert!(queued.queued() && queued.working());
    assert!(matches!(queued.cancel_queued("a"), Some(ComposerCommand::CancelQueued { session_id, .. }) if session_id == "s1"));
    let mut requesting = open("running", "requesting");
    assert!(!requesting.queued() && requesting.cancel_queued("a").is_none());
    assert!(matches!(requesting.interrupt("b"), Some(ComposerCommand::Interrupt { .. })));
}

#[test]
fn a_cancelled_queue_is_read_again_so_the_line_goes_away() {
    let mut c = open("running", "queued");
    assert!(c.cancel_queued("a").is_some());
    let effect = c.on_written(Op::CancelQueued, "s1", Ok(()));
    assert!(effect.clear.is_none(), "cancelling touches no typed text");
    assert!(matches!(effect.commands.as_slice(), [ComposerCommand::ReadSession { .. }]));
}

#[test]
fn a_mode_or_model_the_host_did_not_offer_is_never_sent() {
    let mut c = open("ready", "");
    assert!(c.set_mode("bypass", "a").is_none());
    assert!(matches!(c.set_mode("plan", "b"), Some(ComposerCommand::SetMode { mode, .. }) if mode == "plan"));
    c.on_written(Op::SetMode, "s1", Ok(()));
    // A read-only chip offers nothing.
    c.on_state(9, "s1", Ok(SessionComposer { mode_chip: ModeChip { read_only: true, ..ModeChip::default() }, ..host_in("ready", "") }));
    assert!(c.set_mode("plan", "c").is_none());
    // Models come from the host's menu for this vendor, once read.
    assert!(c.set_model("m1", "d").is_none(), "no menu read yet");
    assert!(matches!(c.read_models().as_slice(), [ComposerCommand::ReadDraft { workspace_id, .. }] if workspace_id == "w1"));
    c.on_draft(10, "w1", Ok(Box::new(draft(false))));
    assert!(c.set_model("m2", "e").is_none());
    assert!(matches!(c.set_model("m1", "f"), Some(ComposerCommand::SetModel { model, .. }) if model == "m1"));
    c.on_written(Op::SetModel, "s1", Ok(()));
    assert!(matches!(c.set_model("", "g"), Some(ComposerCommand::SetModel { model, .. }) if model.is_empty()), "the default row");
}

#[test]
fn a_draft_starts_a_session_with_the_hosts_choice_and_the_accepted_start_opens_it() {
    let mut c = open_draft(false);
    assert_eq!(c.action(), Some(Action::Start));
    let Some(ComposerCommand::Start { spec, command_id, .. }) = c.submit("build it", "id1") else { panic!("no start") };
    assert_eq!((spec.workspace_id.as_str(), spec.root_name.as_str(), spec.model.as_str()), ("w1", "app", "m1"));
    assert_eq!(command_id, "id1");
    assert!(c.busy_with(Op::Start));
    let effect = c.on_started("draft:w1", Ok(started("new", "id1", Ok(()))));
    assert_eq!(effect.select.as_deref(), Some("new"), "the new session is selected");
    assert_eq!(effect.clear, Some(("draft:w1".to_owned(), "build it".to_owned())));
    assert!(!c.busy());
}

#[test]
fn a_blocked_draft_cannot_start_and_a_failed_start_keeps_the_text() {
    let mut blocked = open_draft(true);
    assert_eq!(blocked.action(), None);
    assert_eq!(blocked.draft().map(|d| d.send_hint.as_str()), Some("no folder"));
    assert!(blocked.submit("x", "a").is_none());
    let mut c = open_draft(false);
    assert!(c.submit("x", "a").is_some());
    let effect = c.on_started("draft:w1", Err(failure("workspace.root_missing")));
    assert!(effect.clear.is_none() && effect.select.is_none());
    assert_eq!(c.error(), Some("workspace.root_missing"));
}

#[test]
fn a_start_whose_first_send_failed_opens_the_session_and_moves_the_text_to_it() {
    let mut c = open_draft(false);
    assert!(c.submit("my first prompt", "a").is_some());
    let effect = c.on_started("draft:w1", Ok(started("new", "a", Err(failure("vendor.needs_login")))));
    assert_eq!(effect.select.as_deref(), Some("new"));
    // The draft's input empties: the text moves to the session's own composer with the failure.
    assert_eq!(effect.clear, Some(("draft:w1".to_owned(), "my first prompt".to_owned())));
    let Some(handoff) = effect.handoff else { panic!("the session's composer takes over") };
    assert_eq!(handoff.session_id, "new");
    let mut own = ComposerState::default();
    own.adopt(handoff);
    let (restored, _) = own.show(Target::Session("new".into()), None, "");
    assert_eq!(restored.as_deref(), Some("my first prompt"));
    assert_eq!(own.error(), Some("vendor.needs_login"), "the failure shows on the new session, where one more Enter sends");
    // The draft kept nothing of it.
    assert_eq!(c.error(), None);
    let (back, _) = c.show(Target::Draft("w1".into()), Some("draft:w1"), "");
    assert_eq!(back, None);
}

#[test]
fn a_stale_state_answer_or_one_for_another_session_is_dropped() {
    let mut c = open("ready", "");
    c.on_state(5, "s1", Ok(SessionComposer { stopped: true, send_resumes: false, ..host() }));
    assert!(c.host().is_some_and(|h| h.stopped));
    // An older answer arriving late does not cover the newer one.
    c.on_state(3, "s1", Ok(host_in("running", "")));
    assert!(c.host().is_some_and(|h| h.stopped) && !c.working());
    c.on_state(7, "s1", Ok(host_in("running", "")));
    c.on_state(6, "s1", Ok(host_in("ready", "")));
    assert!(c.working(), "the newer answer stays");
    // Another session's answer is not this one's.
    c.on_state(99, "other", Ok(SessionComposer { stopped: true, ..host() }));
    assert!(c.host().is_some_and(|h| !h.stopped));
    // A failure takes its number: an older success cannot cover it, and the last answer stays on screen.
    c.on_state(8, "s1", Err(failure("unavailable")));
    c.on_state(4, "s1", Ok(SessionComposer { stopped: true, ..host() }));
    assert!(c.host().is_some_and(|h| !h.stopped) && c.working());
}

#[test]
fn signals_make_one_round_at_a_time_and_one_more_after_settling() {
    let mut c = open("running", "");
    assert!(matches!(c.signal().as_slice(), [ComposerCommand::ReadSession { .. }]), "idle: a read at once");
    assert!(c.signal().is_empty() && c.signal().is_empty(), "in flight: marked dirty only");
    assert!(!c.take_settle(), "the answer is still out");
    c.on_state(11, "s1", Ok(host_in("running", "")));
    assert!(c.take_settle(), "the round ended dirty: settle first");
    assert!(!c.take_settle());
    assert!(c.signal().is_empty(), "settling: no read until it is over");
    assert!(matches!(c.settled().as_slice(), [ComposerCommand::ReadSession { .. }]));
    assert!(c.settled().is_empty(), "nothing more was asked");
}

#[test]
fn a_prompt_over_the_cap_is_refused_with_its_own_reason_and_never_cut() {
    let mut c = open("ready", "");
    assert!(c.submit(&"a".repeat(MAX_PROMPT_BYTES + 1), "a").is_none());
    assert_eq!(c.error(), Some("prompt.too_long"));
    assert!(!c.busy());
    assert!(c.submit("   \n ", "a").is_none(), "blank text sends nothing");
    assert!(c.submit(&"a".repeat(MAX_PROMPT_BYTES), "a").is_some());
}

#[test]
fn a_retry_after_a_lost_connection_keeps_its_command_id_and_another_failure_does_not() {
    let mut c = open("ready", "");
    let Some(first) = c.submit("hello", "id1") else { panic!("no send") };
    c.remember(&first);
    c.on_written(Op::Send, "s1", Err(failure("unavailable")));
    assert!(matches!(c.submit("hello", "id2"), Some(ComposerCommand::Send { command_id, .. }) if command_id == "id1"));
    c.on_written(Op::Send, "s1", Err(failure("vendor.capacity")));
    assert!(matches!(c.submit("hello", "id3"), Some(ComposerCommand::Send { command_id, .. }) if command_id == "id3"));
}

#[test]
fn a_draft_pick_asks_the_host_to_compute_the_menus_again_and_another_vendor_resets_the_effort() {
    let mut c = open_draft(false);
    let reads = c.pick_effort("high");
    assert!(matches!(reads.as_slice(), [ComposerCommand::ReadDraft { choice: Some(Choice { effort, .. }), .. }] if effort == "high"));
    let reads = c.pick_model(VendorKind::Codex, "gpt");
    assert!(
        matches!(reads.as_slice(), [ComposerCommand::ReadDraft { choice: Some(Choice { vendor: Some(VendorKind::Codex), model, effort, .. }), .. }]
        if model == "gpt" && effort.is_empty())
    );
}

#[test]
fn an_effort_the_model_does_not_offer_is_reset_to_auto_and_a_listing_is_asked_again() {
    let mut c = open_draft(false);
    let mut answer = draft(false);
    answer.choice.effort = "max".into();
    answer.effort_reset_note = "Effort reset to Auto".into();
    let reads = c.on_draft(2, "w1", Ok(Box::new(answer)));
    assert!(matches!(reads.as_slice(), [ComposerCommand::ReadDraft { choice: Some(Choice { effort, .. }), .. }] if effort.is_empty()));
    let mut loading = draft(false);
    loading.groups[0].loading = true;
    c.on_draft(3, "w1", Ok(Box::new(loading)));
    assert!(c.draft().is_some_and(Draft::loading), "the store polls while a group loads");
    // A draft answer for another workspace or older than the newest is dropped.
    c.on_draft(4, "w9", Ok(Box::new(draft(true))));
    c.on_draft(1, "w1", Ok(Box::new(draft(true))));
    assert!(c.draft().is_some_and(|d| !d.send_blocked));
}

#[test]
fn typed_text_follows_each_target_it_was_typed_for() {
    let mut c = open("ready", "");
    let (restored, _) = c.show(Target::Session("s2".into()), Some("s1"), "half a thought");
    assert_eq!(restored.as_deref(), Some(""), "s2 has nothing kept");
    let (restored, _) = c.show(Target::Session("s1".into()), Some("s2"), "");
    assert_eq!(restored.as_deref(), Some("half a thought"));
    let (same, reads) = c.show(Target::Session("s1".into()), Some("s1"), "kept as is");
    assert!(same.is_none() && reads.is_empty(), "the input already shows this target");
}

#[test]
fn an_answer_for_a_session_the_user_left_clears_only_its_own_kept_text() {
    let mut c = open("ready", "");
    assert!(c.submit("hello", "a").is_some());
    c.show(Target::Session("s2".into()), Some("s1"), "hello");
    let effect = c.on_written(Op::Send, "s1", Ok(()));
    assert_eq!(effect.clear.map(|(key, _)| key).as_deref(), Some("s1"));
    let (restored, _) = c.show(Target::Session("s1".into()), Some("s2"), "");
    assert_eq!(restored.as_deref(), Some(""), "the sent text is not brought back");
}

#[test]
fn a_connection_that_came_back_frees_the_writes_that_will_never_answer() {
    let mut c = open("ready", "");
    assert!(c.submit("hello", "a").is_some());
    c.reconnected();
    assert!(!c.busy());
}
