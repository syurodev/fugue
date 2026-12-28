//! The gating of "Send now" (FUG-684): only a waiting message, only while the host offers it, one call at a time, and
//! a refusal that shows in the composer without touching a write in flight.

use fugue_hostlink::pb::transcript::{TranscriptRowChip, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec};
use fugue_hostlink::{Command, ComposerCommand, ComposerUpdate, Live, RowsCommand, RowsUpdate, RowsWindow, Update};
use gpui::TestAppContext;

use super::{SendNowWords, TAKEN_MS, WAITING};
use crate::composer_tests::{failure, open};
use crate::rows_model::{Read, RowsState};
use crate::session_panes_tests::{apply, linked, show, Linked};

fn item(id: &str, chip: &str) -> TranscriptRowItem {
    let chips = vec![TranscriptRowChip { kind: chip.into(), label: "Waiting".into(), tooltip: String::new() }];
    TranscriptRowItem {
        item_id: id.into(),
        revision: 1,
        sequence: 1,
        spec: Some(TranscriptRowSpec { verb: "message".into(), chips, ..Default::default() }),
        message: None,
    }
}

fn state() -> RowsState {
    let mut state = RowsState::default();
    let step = state.select(Some("s1".into()));
    let tag = step.reads.iter().find_map(|r| if let Read::Rows { tag, .. } = r { Some(*tag) } else { None }).unwrap_or(0);
    let window = window();
    state.on_window("s1", tag, Ok(Box::new(window)));
    state
}

/// A message that waits (`u1`) and one not delivered (`u2`).
fn window() -> RowsWindow {
    let row = |id: &str| TranscriptRowRecord { key: id.into(), r#type: "user".into(), item_id: id.into(), ..Default::default() };
    RowsWindow {
        rows: vec![row("u1"), row("u2")],
        items: vec![item("u1", WAITING), item("u2", "not_delivered")],
        has_more: false,
        next_before_sequence: 0,
        sequence: 1,
        start_sequence: 1,
        end_sequence: 1,
        partial_turn: false,
    }
}

fn offered() -> SendNowWords {
    SendNowWords { label: "Send now".into(), tooltip: "Claude takes your waiting messages now.".into() }
}

#[test]
fn it_is_asked_only_where_offered_and_only_for_a_message_that_waits() {
    let mut state = state();
    assert!(state.request_send_now("u1", "c1".into()).is_none());
    assert!(state.set_send_now(offered()) && !state.set_send_now(offered()));
    assert!(state.request_send_now("u2", "c1".into()).is_none());
    assert!(state.request_send_now("gone", "c1".into()).is_none());
    let command = state.request_send_now("u1", "c1".into());
    assert!(matches!(
        command,
        Some(ComposerCommand::SendNow { command_id, session_id, item_id }) if command_id == "c1" && session_id == "s1" && item_id == "u1"
    ));
}

#[test]
fn one_call_per_message_until_it_is_answered() {
    let mut state = state();
    state.set_send_now(offered());
    assert!(state.request_send_now("u1", "c1".into()).is_some());
    assert!(state.sending_now("u1") && state.request_send_now("u1", "c2".into()).is_none());
    assert!(!state.on_sent_now("u1", "c2") && state.sending_now("u1"));
    assert!(state.on_sent_now("u1", "c1") && !state.on_sent_now("u1", "c1"));
    assert!(state.request_send_now("u1", "c2".into()).is_some());
    assert!(state.clear_task_controls_inflight() && !state.clear_task_controls_inflight());
    assert!(!state.sending_now("u1"));
}

#[test]
fn a_refusal_shows_with_the_hosts_sentence_and_leaves_the_composer_free() {
    let mut composer = open("running", "");
    let said = Some("Claude did not accept the request.".to_owned());
    composer.on_hurried("s1", "u1", said, Err(failure("vendor.session_state")));
    assert_eq!(composer.failure_line(None), Some("Claude did not accept the request."));
    assert!(!composer.busy());
    // A press that goes through takes the words of the one before with it.
    composer.on_hurried("s1", "u1", None, Ok(()));
    assert_eq!(composer.failure_line(None), None);
}

#[test]
fn a_failure_without_a_sentence_says_that_the_message_still_waits() {
    for code in ["vendor.unsupported", "vendor.turn_not_active", "rate_limited", "deadline_exceeded", "unavailable", "internal"] {
        let mut composer = open("running", "");
        composer.on_hurried("s1", "u1", None, Err(failure(code)));
        let line = composer.failure_line(None).unwrap_or_default();
        assert!(line.contains("still waits") && !line.to_lowercase().contains("send again"), "{code}: {line}");
    }
}

#[test]
fn an_accepted_press_says_nothing() {
    let mut composer = open("running", "");
    // The line of a write whose refusal is still to come is not this call's to take.
    composer.on_line("s1", "Restart the Fugue host.".into());
    composer.on_hurried("s1", "u1", None, Ok(()));
    assert_eq!(composer.error(), None);
    assert!(composer.pending_line.is_some());
}

#[test]
fn a_message_that_waited_is_taken_once_and_one_not_delivered_is_not() {
    let mut state = state();
    assert!(!state.just_taken("u1", 0));
    let mut taken = TranscriptRowSpec::default();
    state.task_controls.send_now.saw("u1", &taken, 10);
    assert!(state.just_taken("u1", 10) && state.just_taken("u1", 10 + TAKEN_MS) && !state.just_taken("u1", 11 + TAKEN_MS));
    // It waits again in no case but the host's: then the mark goes.
    state.task_controls.send_now.saw("u1", &item("u1", WAITING).spec.unwrap(), 20);
    assert!(!state.just_taken("u1", 20));
    taken.chips = item("u1", "not_delivered").spec.unwrap().chips;
    state.task_controls.send_now.saw("u1", &taken, 30);
    assert!(!state.just_taken("u1", 30));
}

#[test]
fn a_failure_goes_with_the_message_it_was_about() {
    let mut composer = open("running", "");
    composer.on_hurried("s1", "u1", None, Err(failure("internal")));
    assert_eq!(composer.send_now_failed(), Some("u1"));
    assert!(composer.forget_send_now_failure() && !composer.forget_send_now_failure());
    assert_eq!((composer.failure_line(None), composer.send_now_failed()), (None, None));
    // A failure of something else is not its to take.
    composer.error = Some(("s1".into(), "internal".into()));
    composer.hurried = Some("u1".into());
    assert!(!composer.forget_send_now_failure() && composer.error.is_some());
}

/// Answers the newest rows read of the pane with `window`.
fn answer(l: &mut Linked, window: RowsWindow, cx: &mut TestAppContext) {
    cx.executor().advance_clock(std::time::Duration::from_secs(5));
    cx.run_until_parked();
    let mut tag = None;
    while let Ok(command) = l.sent.try_recv() {
        if let Command::Rows(RowsCommand::Read { tag: asked, .. }) = command {
            tag = Some(asked);
        }
    }
    let tag = tag.unwrap_or_else(|| panic!("no rows read"));
    let update = RowsUpdate::Window { session_id: "s1".into(), tag, result: Ok(Box::new(window)) };
    apply(l, Update::Rows(update), cx);
}

#[gpui::test]
fn the_failure_goes_with_the_read_that_shows_the_message_delivered(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["s1"], cx);
    answer(&mut l, window(), cx);
    let refused = ComposerUpdate::Hurried {
        session_id: "s1".into(),
        item_id: "u1".into(),
        command_id: "c1".into(),
        line: None,
        result: Err(failure("internal")),
    };
    apply(&l, Update::Composer(refused), cx);
    let store = l.store.clone();
    let shown = |cx: &mut TestAppContext| {
        cx.update(|cx| store.read(cx).pane("s1").map(|pane| pane.composer.read(cx).state().send_now_failed().is_some()))
    };
    assert_eq!(shown(cx), Some(true));
    // The host says something changed; its next read shows the message without its chip.
    apply(&l, Update::Live { session_id: "s1".into(), live: Live::State }, cx);
    assert_eq!(shown(cx), Some(true));
    let mut delivered = window();
    delivered.items[0].revision = 2;
    delivered.items[0].spec = delivered.items[0].spec.take().map(|spec| TranscriptRowSpec { chips: Vec::new(), ..spec });
    (delivered.sequence, delivered.end_sequence) = (2, 2);
    answer(&mut l, delivered, cx);
    assert_eq!(shown(cx), Some(false));
}
