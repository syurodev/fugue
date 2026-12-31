//! The one-shimmer choice (FUG-706): the words that wait for a first row, else the lowest running row, and none while "running" is idle or
//! may be stale.

use std::collections::HashSet;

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
    assert_eq!(pick(&running(), true, Hush::default(), &HashSet::new(), true), Shimmer::Words);
}

#[test]
fn without_words_the_lowest_running_row_shimmers() {
    assert_eq!(pick(&running(), false, Hush::default(), &HashSet::new(), true), at("c"));
    let older = state(vec![work("g", true), row("t", "reasoning")], vec![thought("t", true)]);
    assert_eq!(pick(&older, false, Hush::default(), &HashSet::new(), true), at("t"));
    let group = state(vec![work("g", true), row("t", "reasoning")], vec![thought("t", false)]);
    assert_eq!(pick(&group, false, Hush::default(), &HashSet::new(), true), at("g"));
}

/// A subagent left in the background keeps its group "running" after its turn: a later turn must not light it.
#[test]
fn an_older_turns_running_row_does_not_shimmer_in_a_later_turn() {
    let footed = TranscriptRowRecord { footer: "12s".into(), ..row("a1", "assistant") };
    let rows = state(vec![row("u1", "user"), work("old", true), footed, row("u2", "user"), row("a2", "assistant")], Vec::new());
    assert_eq!(pick(&rows, false, Hush::default(), &HashSet::new(), true), Shimmer::None);
    // With no footer, what was there when the turn began and stands above its message is older.
    let rows = state(vec![row("u1", "user"), work("old", true), row("u2", "user"), row("a2", "assistant")], Vec::new());
    let before = HashSet::from(["u1".to_owned(), "old".to_owned()]);
    assert_eq!(pick(&rows, false, Hush::default(), &before, true), Shimmer::None);
    // A message sent into the turn does not make the turn's own group older.
    let rows = state(vec![row("u1", "user"), work("now", true), row("u2", "user")], Vec::new());
    assert_eq!(pick(&rows, false, Hush::default(), &HashSet::from(["u1".to_owned()]), true), at("now"));
}

#[test]
fn between_two_tools_the_last_row_of_the_turn_goes_on() {
    let shimmer = |rows: &RowsState, goes_on| pick(rows, false, Hush::default(), &HashSet::new(), goes_on);
    let asked = || row("u", "user");
    let done = state(vec![asked(), work("g", false)], Vec::new());
    assert_eq!(shimmer(&done, true), at("g"));
    assert_eq!(shimmer(&done, false), Shimmer::None, "a run that is over");
    let thinking = state(vec![asked(), row("t", "reasoning")], vec![thought("t", false)]);
    assert_eq!(shimmer(&thinking, true), at("t"));
    let compacted = state(vec![asked(), row("c", "compaction")], vec![compaction("c", "done")]);
    assert_eq!(shimmer(&compacted, true), at("c"));
    let failed = state(vec![asked(), row("c", "compaction")], vec![compaction("c", "failed")]);
    assert_eq!(shimmer(&failed, true), Shimmer::None);
    // Prose or a banner at the end: nothing above it is lit in its stead.
    for kind in ["assistant", "other"] {
        let rows = state(vec![asked(), work("g", false), row("x", kind)], Vec::new());
        assert_eq!(shimmer(&rows, true), Shimmer::None, "{kind}");
    }
    let run = state(vec![work("g", false), row("live", "live")], Vec::new());
    assert_eq!(shimmer(&run, true), at("g"), "a run's live row draws nothing");
    let older = TranscriptRowRecord { footer: "12s".into(), ..row("a", "assistant") };
    let over = state(vec![asked(), older, asked()], Vec::new());
    assert_eq!(shimmer(&over, true), Shimmer::None);
    let older_group = state(vec![work("g", false), row("u", "user")], Vec::new());
    assert_eq!(shimmer(&older_group, true), Shimmer::None);
}

#[test]
fn finished_rows_tool_rows_and_hidden_rows_never_shimmer() {
    let mut hidden = thought("h", true);
    hidden.spec.as_mut().unwrap().hidden = true;
    let rows = state(
        vec![work("g", false), row("t", "reasoning"), row("c", "compaction"), row("tool", "tool"), row("h", "reasoning")],
        vec![thought("t", false), compaction("c", "done"), item("tool", true, None), hidden],
    );
    assert_eq!(pick(&rows, false, Hush::default(), &HashSet::new(), true), Shimmer::None);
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
            assert_eq!(pick(&running(), words, hush, &HashSet::new(), true), Shimmer::None, "{hush:?} {words}");
        }
    }
}

#[test]
fn rows_the_host_holds_back_for_a_locked_vault_do_not_shimmer() {
    let mut rows = running();
    rows.set_locked(true);
    assert_eq!(pick(&rows, false, Hush::default(), &HashSet::new(), true), Shimmer::None);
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
