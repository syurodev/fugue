//! The three cards as the transcript draws them: each is handed its colours, also when the draw that opened it had no
//! time left (FUG-718).

use fugue_store::{
    tool_toggle_key, ApprovalsStore, DetailBody, DetailDiffLine, DetailLabels, DetailText, DiffBody, DiffFile, DiffHunk, DiffLineKind,
    ItemDetail, TerminalBody, Transcript, TranscriptGroupEntry, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec,
    TranscriptWorkGroup,
};
use gpui::prelude::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::Root;
use ui_kit::{drawn_colours, screen_px, spend_draw_budget};

use crate::TranscriptView;

const SESSION: &str = "s1";
/// The text elements of the three cards: a command, a read file and a diff.
const CARDS: [&str; 3] = ["command:card-command", "text:card-read", "diff-text:card-diff:diff:0"];

fn detail(item_id: &str, body: DetailBody) -> ItemDetail {
    ItemDetail {
        item_id: item_id.into(),
        revision: 1,
        content_locked: false,
        locked_note: String::new(),
        title: "output".into(),
        reason: String::new(),
        labels: DetailLabels::default(),
        cut: None,
        input: None,
        body: Some(body),
    }
}

fn details() -> [ItemDetail; 3] {
    let terminal = TerminalBody { command_prefix: "$ ".into(), command: "echo \"a\" # b".into(), output: String::new(), spans: Vec::new() };
    let read = DetailText { label: "output".into(), text: "let a = \"b\";".into() };
    let line = DetailDiffLine { kind: DiffLineKind::Add, text: "let c = \"d\";".into(), old_line: 0, new_line: 1 };
    // No header: a row of its own colour would pass for syntax colours.
    let hunk = DiffHunk { header: String::new(), old_start: 1, new_start: 1, lines: vec![line] };
    let file = DiffFile { path: "a.rs".into(), old_path: String::new(), added: 1, removed: 0, hunks: vec![hunk] };
    [
        detail("card-command", DetailBody::Terminal(terminal)),
        detail("card-read", DetailBody::Text(read)),
        detail("card-diff", DetailBody::Diff(DiffBody { files: vec![file] })),
    ]
}

fn item(item_id: &str, sequence: u64) -> TranscriptRowItem {
    let verb = if item_id == "card-read" { "read" } else { "run" };
    let spec = TranscriptRowSpec { opens: true, verb: verb.into(), path: "a.rs".into(), ..Default::default() };
    TranscriptRowItem { item_id: item_id.into(), revision: 1, sequence, spec: Some(spec), message: None }
}

/// One group of the three tool rows, open.
fn rows() -> (Vec<TranscriptRowRecord>, Vec<TranscriptRowItem>) {
    let ids = details().map(|detail| detail.item_id);
    let entries = ids.iter().map(|id| TranscriptGroupEntry { key: id.clone(), item_id: id.clone(), ..Default::default() });
    let group = TranscriptWorkGroup {
        item_ids: ids.to_vec(),
        header: "Worked".into(),
        open_by_default: true,
        entries: entries.collect(),
        ..Default::default()
    };
    let row = TranscriptRowRecord { key: "work".into(), r#type: "work".into(), group: Some(group), ..Default::default() };
    let items = ids.iter().zip(1..).map(|(id, sequence)| item(id, sequence)).collect();
    (vec![row], items)
}

/// The transcript with the three rows open and their details still on the way.
fn open<'a>(cx: &'a mut TestAppContext) -> (Entity<Transcript>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.set_reduce_motion(true);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        crate::install_composer(cx);
    });
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows("another", cx));
        let approvals = cx.new(|_| ApprovalsStore::new(None));
        shown = Some(transcript.clone());
        Root::new(cx.new(|cx| TranscriptView::new(transcript, approvals, cx)), window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(1400.0)));
    let transcript: Entity<Transcript> = shown.unwrap_or_else(|| panic!("not built"));
    let (rows, items) = rows();
    transcript.update(cx, |t, cx| {
        t.report_rows(SESSION, rows, items, cx);
        for detail in details() {
            t.toggle_open(&tool_toggle_key(&detail.item_id), false, 0, cx);
        }
    });
    draw(cx);
    (transcript, cx)
}

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.simulate_next_frame(cx);
        });
    }
    cx.run_until_parked();
}

fn report(transcript: &Entity<Transcript>, cx: &mut VisualTestContext) {
    transcript.update(cx, |t, cx| details().into_iter().for_each(|detail| t.report_detail(SESSION, detail, cx)));
}

/// More than one colour: a diff's line has the colour of its row without any syntax colour.
fn coloured() -> [bool; 3] {
    CARDS.map(|card| drawn_colours(card).is_some_and(|colours| colours > 1))
}

#[gpui::test]
fn the_three_cards_are_drawn_in_their_colours(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx);
    report(&transcript, cx);
    draw(cx);
    assert_eq!(coloured(), [true; 3]);
}

#[gpui::test]
fn a_card_the_draw_had_no_time_for_has_its_colours_at_a_later_draw(cx: &mut TestAppContext) {
    let (transcript, cx) = open(cx);
    spend_draw_budget();
    report(&transcript, cx);
    cx.run_until_parked();
    assert!(CARDS.iter().all(|card| drawn_colours(card).is_some()), "the cards are drawn");
    assert_eq!(coloured(), [false; 3]);
    draw(cx);
    assert_eq!(coloured(), [true; 3]);
}
