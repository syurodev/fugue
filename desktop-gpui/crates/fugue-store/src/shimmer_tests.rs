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
    assert_eq!(pick(&running(), true, Hush::default()), Shimmer::Words);
}

#[test]
fn without_words_the_lowest_running_row_shimmers() {
    assert_eq!(pick(&running(), false, Hush::default()), at("c"));
    let older = state(vec![work("g", true), row("t", "reasoning")], vec![thought("t", true)]);
    assert_eq!(pick(&older, false, Hush::default()), at("t"));
    let group = state(vec![work("g", true), row("t", "reasoning")], vec![thought("t", false)]);
    assert_eq!(pick(&group, false, Hush::default()), at("g"));
}

#[test]
fn finished_rows_tool_rows_and_hidden_rows_never_shimmer() {
    let mut hidden = thought("h", true);
    hidden.spec.as_mut().unwrap().hidden = true;
    let rows = state(
        vec![work("g", false), row("t", "reasoning"), row("c", "compaction"), row("tool", "tool"), row("h", "reasoning")],
        vec![thought("t", false), compaction("c", "done"), item("tool", true, None), hidden],
    );
    assert_eq!(pick(&rows, false, Hush::default()), Shimmer::None);
}

#[test]
fn a_running_line_of_its_own_shimmers() {
    let rows = state(vec![row("o", "other")], vec![item("o", true, None)]);
    assert_eq!(pick(&rows, false, Hush::default()), at("o"));
    let done = state(vec![row("o", "other")], vec![item("o", false, None)]);
    assert_eq!(pick(&done, false, Hush::default()), Shimmer::None);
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
            assert_eq!(pick(&running(), words, hush), Shimmer::None, "{hush:?} {words}");
        }
    }
}

#[test]
fn rows_the_host_holds_back_for_a_locked_vault_do_not_shimmer() {
    let mut rows = running();
    rows.set_locked(true);
    assert_eq!(pick(&rows, false, Hush::default()), Shimmer::None);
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
