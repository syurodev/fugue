//! The stopped-session banner's rules (FUG-558): when it shows, what it offers, the pending and failed states of Resume
//! and Close, and that a second click while one runs sends nothing.

use fugue_hostlink::{Choice, ComposerCommand, Enter, SessionComposer, StoppedNotice, VendorKind};

use crate::composer_model::{ComposerState, Op, Target};
use crate::composer_tests::{failure, host, info, open_with};

fn notice(needs_banner: bool) -> StoppedNotice {
    StoppedNotice {
        title: "Session detached".into(),
        reason: "The host restarted while this session ran.".into(),
        next: "Send or Resume continues.".into(),
        needs_banner,
        resuming_hint: "Resuming this session…".into(),
    }
}

fn stopped(state: &str, resumable: bool, needs_banner: bool) -> ComposerState {
    let mut session = info(state, "");
    session.resumable = resumable;
    // Stands in for the host: Close is offered for a session that is stopped and not closed.
    session.closable = state == "detached";
    open_with(SessionComposer { stopped: true, send_resumes: resumable, notice: Some(notice(needs_banner)), session, ..host() })
}

#[test]
fn the_banner_shows_only_for_a_stopped_session_the_host_says_needs_one() {
    assert!(stopped("detached", true, true).stopped_notice().is_some());
    assert!(stopped("closed", true, false).stopped_notice().is_none(), "a quiet stop has no banner");
    let mut running = open_with(SessionComposer { session: info("running", ""), ..host() });
    assert!(running.stopped_notice().is_none() && !running.resumable());
    assert!(running.resume("c").is_none(), "nothing resumes a session that runs");
}

#[test]
fn resume_is_offered_when_the_host_says_resumable_and_close_only_for_a_detached_session() {
    let detached = stopped("detached", true, true);
    assert!(detached.resumable() && detached.closable());
    let closed = stopped("closed", true, true);
    assert!(closed.resumable() && !closed.closable());
    let blocked = stopped("detached", false, true);
    assert!(!blocked.resumable() && blocked.closable());
}

#[test]
fn a_resume_is_pending_until_the_host_answers_and_a_second_click_sends_nothing() {
    let mut c = stopped("detached", true, true);
    let command = c.resume("c1");
    assert!(matches!(command, Some(ComposerCommand::Resume { ref session_id, .. }) if session_id == "s1"));
    assert!(c.busy_with(Op::Resume) && c.busy());
    assert!(c.resume("c2").is_none(), "no double send");
    assert!(c.close_session("c3").is_none(), "no other write while one runs");
    let effect = c.on_written(Op::Resume, "s1", Ok(()));
    assert!(c.busy_with(Op::Resume), "pending until a state read shows the session running");
    assert!(c.banner_error().is_none());
    assert!(matches!(effect.commands.as_slice(), [ComposerCommand::ReadSession { .. }]), "the session is read again at once");
}

#[test]
fn a_failed_resume_shows_in_the_banner_not_above_the_input_and_can_be_tried_again() {
    let mut c = stopped("detached", true, true);
    c.resume("c1");
    c.on_written(Op::Resume, "s1", Err(failure("vendor.session_state")));
    assert!(!c.busy());
    assert_eq!(c.banner_error(), Some(("vendor.session_state", None)));
    assert_eq!(c.error(), None, "the composer's own line stays quiet");
    assert!(c.resume("c2").is_some(), "a new try is allowed");
    assert_eq!(c.banner_error(), None, "a new try clears the failure");
    c.on_written(Op::Resume, "s1", Err(failure("unavailable")));
    c.dismiss_banner_error();
    assert_eq!(c.banner_error(), None);
}

#[test]
fn close_calls_close_session_for_a_detached_session() {
    let mut c = stopped("detached", true, true);
    assert!(matches!(c.close_session("c1"), Some(ComposerCommand::Close { .. })));
    assert!(c.busy_with(Op::Close));
}

#[test]
fn a_new_session_like_this_one_takes_its_vendor_model_effort_and_root() {
    let mut session = info("closed", "");
    session.root_name = "app".into();
    let c = open_with(SessionComposer { stopped: true, session, ..host() });
    let choice = c.same_again().unwrap_or_default();
    assert_eq!(
        (choice.vendor, choice.model.as_str(), choice.effort.as_str(), choice.workspace_id.as_str(), choice.root_name.as_str()),
        (Some(VendorKind::Claude), "sonnet", "high", "w1", "app")
    );
}

#[test]
fn close_is_offered_from_the_hosts_flag_not_from_the_state_string() {
    let mut session = info("detached", "");
    session.closable = false;
    let c = open_with(SessionComposer { stopped: true, notice: Some(notice(true)), session, ..host() });
    assert!(!c.closable() && !c.can_close());
    let mut session = info("closed", "");
    session.closable = true;
    let c = open_with(SessionComposer { stopped: true, notice: Some(notice(true)), session, ..host() });
    assert!(c.closable(), "the host's flag decides");
}

#[test]
fn the_hosts_sentence_for_a_refused_resume_is_shown_and_a_missing_one_leaves_the_code_to_be_worded() {
    let mut c = stopped("detached", true, true);
    c.resume("c1");
    c.on_line("s1", "The vendor has not reported a session id.".into());
    c.on_written(Op::Resume, "s1", Err(failure("vendor.session_state")));
    assert_eq!(c.banner_error(), Some(("vendor.session_state", Some("The vendor has not reported a session id."))));
    c.resume("c2");
    c.on_written(Op::Resume, "s1", Err(failure("vendor.session_state")));
    assert_eq!(c.banner_error(), Some(("vendor.session_state", None)), "a sentence is for one failure only");
    c.on_line("other", "Not for this session".into());
    c.resume("c3");
    c.on_written(Op::Resume, "s1", Err(failure("unavailable")));
    assert_eq!(c.banner_error(), Some(("unavailable", None)));
}

#[test]
fn a_refused_send_says_the_hosts_reason_and_the_draft_outlives_the_resume() {
    // The host's answer is older than the state: it still offers Send, and refuses it.
    let mut session = info("detached", "");
    session.resumable = true;
    let mut c = open_with(SessionComposer { stopped: true, enter: Enter::Send, notice: Some(notice(true)), session, ..host() });
    assert!(c.submit("keep this", "c1").is_some());
    c.on_line("s1", "Press Resume to continue this session.".into());
    c.on_written(Op::Send, "s1", Err(failure("vendor.session_state")));
    assert_eq!(c.failure_line(None), Some("Press Resume to continue this session."));
    assert!(c.submit("keep this", "c2").is_some());
    c.on_written(Op::Send, "s1", Err(failure("vendor.session_state")));
    assert!(c.failure_line(None).is_some_and(|line| line.contains("cannot take that now")), "a sentence is for one failure only");
    assert!(c.resume("c3").is_some());
    let resumed = c.on_written(Op::Resume, "s1", Ok(()));
    assert!(resumed.clear.is_none(), "nothing empties the input");
}

#[test]
fn the_hosts_reason_goes_with_its_failure_to_the_next_composer_of_the_session() {
    let quiet = || {
        let mut session = info("detached", "");
        session.resumable = true;
        open_with(SessionComposer { stopped: true, enter: Enter::Send, notice: Some(notice(true)), session, ..host() })
    };
    let refused = |line: Option<&str>| {
        let mut c = quiet();
        assert!(c.submit("keep this", "c1").is_some());
        if let Some(line) = line {
            c.on_line("s1", line.into());
        }
        c.on_written(Op::Send, "s1", Err(failure("vendor.session_state")));
        c.take_handoff("s1", "keep this".into()).unwrap_or_else(|| panic!("a failure is handed on"))
    };
    let mut next = quiet();
    next.adopt(refused(Some("Press Resume to continue this session.")));
    assert_eq!(next.failure_line(None), Some("Press Resume to continue this session."));
    // A failure handed on without one does not get the earlier failure's words.
    next.adopt(refused(None));
    assert!(next.failure_line(None).is_some_and(|line| line.contains("cannot take that now")));
}

#[test]
fn a_failed_resume_on_a_quiet_stop_still_has_its_failure_to_draw() {
    let mut c = stopped("closed", true, false);
    assert!(c.stopped_notice().is_none());
    c.resume("c1");
    c.on_written(Op::Resume, "s1", Err(failure("vendor.session_state")));
    assert_eq!(c.banner_error(), Some(("vendor.session_state", None)));
}

#[test]
fn resume_stays_pending_after_the_hosts_accept_until_a_read_shows_the_session_running() {
    let mut c = stopped("detached", true, true);
    c.resume("c1");
    c.on_written(Op::Resume, "s1", Ok(()));
    assert!(c.busy_with(Op::Resume) && c.resume("c2").is_none(), "a click before the read sends nothing");
    c.on_state(2, "s1", Ok(host_in_running()));
    assert!(!c.busy() && !c.busy_with(Op::Resume));
}

fn host_in_running() -> SessionComposer {
    SessionComposer { session: info("ready", ""), ..host() }
}

#[test]
fn a_session_that_still_reads_stopped_is_let_go_after_two_answers_so_it_is_never_locked_for_good() {
    let mut c = stopped("detached", true, true);
    c.resume("c1");
    c.on_written(Op::Resume, "s1", Ok(()));
    let again = SessionComposer { stopped: true, session: info("detached", ""), ..host() };
    c.on_state(2, "s1", Ok(again.clone()));
    assert!(c.busy());
    c.on_state(3, "s1", Ok(again));
    assert!(!c.busy());
}

#[test]
fn dismissing_one_failure_line_leaves_the_other() {
    let mut c = stopped("detached", true, true);
    c.resume("c1");
    c.on_written(Op::Resume, "s1", Err(failure("vendor.session_state")));
    c.error = Some(("s1".into(), "unavailable".into()));
    c.dismiss_error();
    assert!(c.error().is_none() && c.banner_error().is_some());
    c.error = Some(("s1".into(), "unavailable".into()));
    c.dismiss_banner_error();
    assert!(c.banner_error().is_none() && c.error().is_some());
}

fn draft_choice(root: &str) -> Choice {
    Choice { vendor: Some(VendorKind::Codex), workspace_id: "w1".into(), root_name: root.into(), ..Choice::default() }
}

#[test]
fn seeding_a_shown_draft_picks_the_choice_and_reads_the_draft_with_it() {
    let mut c = ComposerState::default();
    c.show(Target::Draft("w1".into()), None, "");
    let reads = c.seed_for(&Target::Draft("w1".into()), draft_choice("app"));
    assert!(
        matches!(reads.as_slice(), [ComposerCommand::ReadDraft { choice: Some(Choice { root_name, vendor: Some(VendorKind::Codex), .. }), .. }] if root_name == "app")
    );
    assert_eq!(c.picked.as_ref().map(|p| p.root_name.as_str()), Some("app"));
}

#[test]
fn a_choice_for_a_draft_not_shown_yet_waits_for_it_and_is_dropped_if_another_target_is_wanted() {
    let mut c = ComposerState::default();
    assert!(c.seed_for(&Target::Draft("w1".into()), draft_choice("app")).is_empty());
    let (_, reads) = c.show(Target::Draft("w1".into()), None, "");
    assert!(matches!(
        reads.as_slice(),
        [ComposerCommand::ReadDraft { choice: None, .. }, ComposerCommand::ReadDraft { choice: Some(_), .. }]
    ));

    let mut other = ComposerState::default();
    other.seed_for(&Target::Draft("w1".into()), draft_choice("app"));
    other.want_target(&Target::Draft("w2".into()));
    let (_, reads) = other.show(Target::Draft("w1".into()), None, "");
    assert!(
        matches!(reads.as_slice(), [ComposerCommand::ReadDraft { choice: None, .. }]),
        "the dropped choice is not given to a later draft"
    );
    assert!(other.picked.is_none());
}

#[test]
fn a_host_line_that_met_no_failure_is_not_shown_on_a_later_one() {
    let mut c = stopped("detached", true, true);
    c.resume("c1");
    c.on_line("s1", "Old line.".into());
    c.on_written(Op::Resume, "s1", Ok(()));
    c.on_state(2, "s1", Ok(host_in_running()));
    c.on_state(3, "s1", Ok(SessionComposer { stopped: true, session: info("detached", ""), ..host() }));
    assert!(c.resume("c2").is_some());
    c.on_written(Op::Resume, "s1", Err(failure("unavailable")));
    assert_eq!(c.banner_error(), Some(("unavailable", None)), "a line from an earlier write is gone");

    c.on_line("s1", "Before the reconnect.".into());
    c.reconnected();
    assert!(c.resume("c3").is_some());
    c.on_written(Op::Resume, "s1", Err(failure("unavailable")));
    assert_eq!(c.banner_error(), Some(("unavailable", None)));
}
