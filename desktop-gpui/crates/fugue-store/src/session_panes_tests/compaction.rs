//! A compaction that finishes in a pane's transcript reads that pane's context usage again (FUG-581).

use fugue_hostlink::pb::transcript::transcript_row_spec::Detail;
use fugue_hostlink::pb::transcript::{TranscriptCompactedRow, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec};
use fugue_hostlink::{
    Command, ComposerUpdate, ContextUsage, ControlsCommand, ControlsUpdate, Live, RowsCommand, RowsUpdate, RowsWindow, Update,
};
use gpui::TestAppContext;

use super::{apply, linked, show, shown_composers, Linked};
use crate::composer_tests::host_in;

/// The tags of the rows reads and the tickets of the usage reads sent since the last call.
fn sent(l: &mut Linked) -> (Vec<u64>, Vec<u64>) {
    let (mut rows, mut usage) = (Vec::new(), Vec::new());
    while let Ok(command) = l.sent.try_recv() {
        match command {
            Command::Rows(RowsCommand::Read { tag, .. }) => rows.push(tag),
            Command::Controls(ControlsCommand::ReadUsage { ticket, .. }) => usage.push(ticket),
            _ => {}
        }
    }
    (rows, usage)
}

fn window(phase: &str, revision: u64) -> Box<RowsWindow> {
    let detail = Detail::Compacted(TranscriptCompactedRow { phase: phase.into(), ..Default::default() });
    let spec = TranscriptRowSpec { detail: Some(detail), ..Default::default() };
    let row = TranscriptRowRecord { key: "c".into(), r#type: "notice".into(), item_id: "c".into(), ..Default::default() };
    Box::new(RowsWindow {
        rows: vec![row],
        items: vec![TranscriptRowItem { item_id: "c".into(), revision, sequence: 3, spec: Some(spec), message: None }],
        has_more: false,
        next_before_sequence: 0,
        sequence: revision,
        start_sequence: 1,
        end_sequence: 3,
        partial_turn: false,
    })
}

fn answer(l: &Linked, tag: u64, phase: &str, revision: u64, cx: &mut TestAppContext) {
    let update = RowsUpdate::Window { session_id: "a".into(), tag, result: Ok(window(phase, revision)) };
    apply(l, Update::Rows(update), cx);
}

fn answer_usage(l: &Linked, ticket: u64, cx: &mut TestAppContext) {
    let update = ControlsUpdate::Usage { ticket, session_id: "a".into(), result: Ok(Box::new(ContextUsage::default())) };
    apply(l, Update::Controls(update), cx);
}

/// What the composer's view does when it draws; the usage reads it asked for.
fn draw(l: &mut Linked, cx: &mut TestAppContext) -> Vec<u64> {
    cx.update(|cx| {
        let pane = l.store.read(cx).pane("a").cloned().unwrap_or_else(|| panic!("a pane"));
        pane.composer.update(cx, |c, cx| c.ensure_controls(cx));
    });
    sent(l).1
}

/// A transcript event, then the tail answered with the compaction; the usage reads that followed.
fn tail(l: &mut Linked, phase: &str, revision: u64, cx: &mut TestAppContext) -> Vec<u64> {
    apply(l, Update::Live { session_id: "a".into(), live: Live::State }, cx);
    let (rows, _) = sent(l);
    assert_eq!(rows.len(), 1);
    answer(l, rows[0], phase, revision, cx);
    sent(l).1
}

#[gpui::test]
fn a_finished_compaction_reads_the_context_usage_once_even_behind_a_read_in_flight(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    let (rows, _) = sent(&mut l);
    shown_composers(&l, &["a"], cx);
    let state = ComposerUpdate::State { seq: 1, session_id: "a".into(), result: Ok(Box::new(host_in("running", ""))) };
    apply(&l, Update::Composer(state), cx);
    answer(&l, rows[0], "running", 1, cx);
    let mounted = draw(&mut l, cx);
    assert_eq!(mounted.len(), 1);

    // It finishes while the read made on mount is still out: that answer may be from before.
    assert!(tail(&mut l, "done", 2, cx).is_empty(), "no second read while one is in flight");
    answer_usage(&l, mounted[0], cx);
    let again = draw(&mut l, cx);
    assert_eq!(again.len(), 1);
    answer_usage(&l, again[0], cx);
    assert!(draw(&mut l, cx).is_empty());

    assert!(tail(&mut l, "done", 3, cx).is_empty(), "the same compaction, revised");
    assert!(draw(&mut l, cx).is_empty());
}
