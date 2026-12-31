//! The one-shimmer choice (FUG-706): the words that wait for a first row, else the lowest running row, and none while "running" is idle or
//! may be stale.

use fugue_hostlink::pb::transcript::{TranscriptRowItem, TranscriptRowSpec, TranscriptWorkGroup};

use super::*;
use crate::{TranscriptCompactedRow, TranscriptReasoningRow};

fn row(key: &str, kind: &str) -> TranscriptRowRecord {
    TranscriptRowRecord { key: key.into(), r#type: kind.into(), item_id: key.into(), ..Default::default() }
}

fn work(key: &str, running: bool) -> TranscriptRowRecord {
    let group = TranscriptWorkGroup { running, header: "Reading".into(), ..Default::default() };
    TranscriptRowRecord { group: Some(group), ..row(key, "work") }
}

fn item(id: &str, running: bool, detail: Option<RowDetail>) -> TranscriptRowItem {
    let spec = TranscriptRowSpec { label: "Thinking".into(), running, detail, ..Default::default() };
    TranscriptRowItem { item_id: id.into(), revision: 1, sequence: 1, spec: Some(spec), message: None }
}

fn thought(id: &str, running: bool) -> TranscriptRowItem {
    item(id, running, Some(RowDetail::Reasoning(TranscriptReasoningRow::default())))
}

fn compaction(id: &str, phase: &str) -> TranscriptRowItem {
    item(id, false, Some(RowDetail::Compacted(TranscriptCompactedRow { phase: phase.into(), ..Default::default() })))
}

fn state(rows: Vec<TranscriptRowRecord>, items: Vec<TranscriptRowItem>) -> RowsState {
    let mut state = RowsState::default();
    state.apply_subagent_page("s", rows, items, false, 0, false);
    state
}

fn running() -> RowsState {
    state(
        vec![work("g", true), row("t", "reasoning"), row("c", "compaction"), row("a", "assistant")],
        vec![thought("t", true), compaction("c", "running")],
    )
}

fn at(key: &str) -> Shimmer {
    Shimmer::Row(key.into())
}

#[test]
fn the_waiting_words_win_over_every_running_row() {
    assert_eq!(pick(&running(), true, Hush::default(), true), Shimmer::Words);
}

#[test]
fn without_words_the_lowest_running_row_shimmers() {
    assert_eq!(pick(&running(), false, Hush::default(), true), at("c"));
    let older = state(vec![work("g", true), row("t", "reasoning")], vec![thought("t", true)]);
    assert_eq!(pick(&older, false, Hush::default(), true), at("t"));
    let group = state(vec![work("g", true), row("t", "reasoning")], vec![thought("t", false)]);
    assert_eq!(pick(&group, false, Hush::default(), true), at("g"));
}

fn current(row: TranscriptRowRecord) -> TranscriptRowRecord {
    TranscriptRowRecord { current_turn: true, ..row }
}

/// A subagent left in the background keeps its group "running" after its turn: a later turn must not light it.
#[test]
fn an_older_turns_running_row_does_not_shimmer_in_a_later_turn() {
    let rows = state(vec![work("old", true), current(row("u2", "user")), current(row("a2", "assistant"))], Vec::new());
    assert_eq!(pick(&rows, false, Hush::default(), true), Shimmer::None);
    // A group of this turn does run, wherever in the turn it stands.
    let rows = state(vec![current(work("now", true)), current(work("later", false))], Vec::new());
    assert_eq!(pick(&rows, false, Hush::default(), true), at("now"));
}

#[test]
fn between_two_tools_the_last_row_that_can_sweep_goes_on() {
    let shimmer = |rows: &RowsState, goes_on| pick(rows, false, Hush::default(), goes_on);
    let asked = || current(row("u", "user"));
    let finished = || current(work("g", false));
    let done = state(vec![asked(), finished()], Vec::new());
    assert_eq!(shimmer(&done, true), at("g"));
    assert_eq!(shimmer(&done, false), Shimmer::None, "not at work");
    let thinking = state(vec![asked(), current(row("t", "reasoning"))], vec![thought("t", false)]);
    assert_eq!(shimmer(&thinking, true), at("t"));
    let compacted = state(vec![asked(), current(row("c", "other"))], vec![compaction("c", "done")]);
    assert_eq!(shimmer(&compacted, true), at("c"));
    // A message sent into the turn, a card or notice, a failed compaction and hook runs are passed over.
    for passed in [asked(), current(row("x", "other")), TranscriptRowRecord { preamble: true, ..current(work("h", false)) }] {
        let rows = state(vec![asked(), finished(), passed], Vec::new());
        assert_eq!(shimmer(&rows, true), at("g"));
    }
    let failed = state(vec![asked(), finished(), current(row("c", "other"))], vec![compaction("c", "failed")]);
    assert_eq!(shimmer(&failed, true), at("g"));
    // Prose is motion of its own: nothing above it is lit.
    let prose = state(vec![asked(), finished(), current(row("a", "assistant"))], Vec::new());
    assert_eq!(shimmer(&prose, true), Shimmer::None);
    // Never past the start of the turn.
    let fresh = state(vec![work("old", false), asked()], Vec::new());
    assert_eq!(shimmer(&fresh, true), Shimmer::None);
    let headless = TranscriptRowRecord { group: Some(TranscriptWorkGroup::default()), ..current(row("n", "work")) };
    assert_eq!(shimmer(&state(vec![asked(), headless], Vec::new()), true), Shimmer::None, "a group with no header");
}

/// The state of a session may come after its rows, or not at all: a finished transcript must not sweep till then.
#[gpui::test]
fn the_last_row_goes_on_only_once_the_session_was_seen_working(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let transcript = cx.new(|cx| crate::Transcript::demo_host_rows("another", cx));
    transcript.update(cx, |t, cx| {
        t.report_rows("s", vec![current(work("g", false))], Vec::new(), cx);
        assert_eq!(t.shimmer(false), Shimmer::None, "no state yet");
        t.set_turn(false, false, cx);
        assert_eq!(t.shimmer(false), at("g"));
        t.set_turn(false, true, cx);
        assert_eq!(t.shimmer(false), Shimmer::None);
    });
}

#[gpui::test]
fn a_live_run_goes_on_between_two_steps_and_an_ended_one_does_not(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let transcript = cx.new(|cx| crate::Transcript::demo_host_rows("s", cx));
    let live = state(vec![work("g", false), row("live", "live")], Vec::new());
    let ended = state(vec![work("g", false)], Vec::new());
    transcript.read_with(cx, |t, _| {
        assert_eq!(t.run_shimmer(&live, false), at("g"));
        assert_eq!(t.run_shimmer(&ended, false), Shimmer::None);
    });
}

#[test]
fn finished_rows_tool_rows_and_hidden_rows_never_shimmer() {
    let mut hidden = thought("h", true);
    hidden.spec.as_mut().unwrap().hidden = true;
    let rows = state(
        vec![work("g", false), row("t", "reasoning"), row("c", "compaction"), row("tool", "tool"), row("h", "reasoning")],
        vec![thought("t", false), compaction("c", "done"), item("tool", true, None), hidden],
    );
    assert_eq!(pick(&rows, false, Hush::default(), true), Shimmer::None);
}

#[test]
fn waiting_offline_and_a_locked_vault_each_silence_the_shimmer() {
    let hushes = [
        Hush { awaiting_user: true, ..Hush::default() },
        Hush { offline: true, ..Hush::default() },
        Hush { vault_locked: true, ..Hush::default() },
    ];
    for hush in hushes {
        for words in [true, false] {
            assert_eq!(pick(&running(), words, hush, true), Shimmer::None, "{hush:?} {words}");
        }
    }
}

#[test]
fn rows_the_host_holds_back_for_a_locked_vault_do_not_shimmer() {
    let mut rows = running();
    rows.set_locked(true);
    assert_eq!(pick(&rows, false, Hush::default(), true), Shimmer::None);
}

#[gpui::test]
fn the_transcript_hushes_for_a_pending_request_a_lost_host_and_a_locked_vault(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let transcript = cx.new(|cx| crate::Transcript::demo_host_rows("another", cx));
    transcript.update(cx, |t, cx| {
        let group = TranscriptWorkGroup { running: true, header: "Reading".into(), ..Default::default() };
        let working = TranscriptRowRecord { group: Some(group), ..row("g", "work") };
        t.report_rows("s", vec![working], Vec::new(), cx);
        assert_eq!(t.shimmer(false), at("g"));
        assert_eq!(t.shimmer(true), Shimmer::None);
        t.set_offline(true, cx);
        assert_eq!(t.shimmer(false), Shimmer::None);
        t.set_offline(false, cx);
        t.hush_vault(true, cx);
        assert_eq!(t.shimmer(false), Shimmer::None);
        t.hush_vault(false, cx);
        t.set_turn(true, false, cx);
        assert_eq!(t.shimmer(false), Shimmer::None);
    });
}

#[gpui::test]
fn a_run_with_no_step_shimmers_its_words_and_else_its_lowest_running_row(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let transcript = cx.new(|cx| crate::Transcript::demo_host_rows("s", cx));
    let empty = state(vec![TranscriptRowRecord { active: true, ..row("e", "empty") }], Vec::new());
    let ended = state(vec![row("e", "empty")], Vec::new());
    let working = state(vec![row("t", "reasoning"), row("live", "live")], vec![thought("t", true)]);
    transcript.read_with(cx, |t, _| {
        assert_eq!(t.run_shimmer(&empty, false), Shimmer::Words);
        assert_eq!(t.run_shimmer(&empty, true), Shimmer::None);
        assert_eq!(t.run_shimmer(&ended, false), Shimmer::None);
        assert_eq!(t.run_shimmer(&working, false), at("t"));
    });
}
