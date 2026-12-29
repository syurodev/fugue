//! The row of what another agent sent, and what the row of a run says when it sent its report so (FUG-677).

use crate::item::Kind;
use crate::row::{project, ProjectOptions, Projection, RowItem, RowSpec};

fn run(report: &str, sent: &str) -> RowItem {
    let mut item = RowItem { id: "run".into(), turn_id: "t1".into(), kind: Kind::Subagent, ..RowItem::default() };
    item.meta.status = "succeeded".into();
    item.meta.task_id = "a1".into();
    item.meta.background = true;
    item.meta.report_sent = sent.into();
    item.view.title = "general-purpose".into();
    item.view.text = report.into();
    item
}

fn from_agent(code: &str, run: &str, text: &str) -> RowItem {
    let mut item = RowItem { id: "report".into(), turn_id: "t2".into(), kind: Kind::Notice, ..RowItem::default() };
    item.meta.code = code.into();
    item.meta.level = "info".into();
    item.meta.resumes = run.into();
    item.view.title = "general-purpose \u{b7} slow job".into();
    item.view.text = text.into();
    item
}

fn projected(items: &[RowItem]) -> Projection {
    project(items, &ProjectOptions::default())
}

fn spec<'a>(projection: &'a Projection, id: &str) -> &'a RowSpec {
    &projection.specs[id]
}

#[test]
fn a_report_is_a_row_of_its_own_that_opens_and_carries_no_text() {
    let rows = projected(&[from_agent("subagent_report", "run", &"word ".repeat(12_000))]);
    assert_eq!((rows.rows.len(), rows.rows[0].row_type), (1, "other"));
    // Never the text of a message: no user bubble, no prompt.
    assert!(rows.messages.is_empty());
    let report = spec(&rows, "report");
    let shown = report.detail.report.as_ref().unwrap();
    assert_eq!((shown.title, shown.run_id.as_str(), shown.open_label), ("Subagent report", "run", "Open subagent"));
    assert_eq!(shown.sender, "general-purpose \u{b7} slow job");
    assert!(report.opens && report.detail.notice.is_none());
    assert!(!serde_json::to_string(shown).unwrap().contains("word"));
}

#[test]
fn a_message_says_whether_its_sender_is_a_run_of_the_session() {
    for (run, title, open) in [("run", "Subagent message", "Open subagent"), ("", "Agent message", "")] {
        let rows = projected(&[from_agent("agent_message", run, "HELLO")]);
        let shown = spec(&rows, "report").detail.report.clone().unwrap();
        assert_eq!((shown.title, shown.open_label), (title, open));
    }
}

#[test]
fn a_locked_or_empty_row_does_not_open() {
    let mut item = from_agent("subagent_report", "run", "RED");
    item.locked = true;
    let rows = projected(&[item]);
    let shown = spec(&rows, "report").detail.report.clone().unwrap();
    assert_eq!((shown.sender.as_str(), shown.locked, shown.locked_label), ("", true, "locked"));
    assert!(!spec(&rows, "report").opens);
    assert!(!spec(&projected(&[from_agent("subagent_report", "", " ")]), "report").opens);
}

#[test]
fn what_was_not_kept_says_so_and_names_nobody() {
    let cases = [
        ("subagent_report_lost", "A subagent's report was not kept because the vault was locked."),
        ("agent_message_lost", "An agent's message was not kept because the vault was locked."),
    ];
    for (code, sentence) in cases {
        let rows = projected(&[from_agent(code, "run", "")]);
        let shown = spec(&rows, "report").detail.report.clone().unwrap();
        assert_eq!((shown.title, shown.sender.as_str()), (sentence, ""));
        assert!(!spec(&rows, "report").opens);
    }
}

#[test]
fn the_row_of_a_run_that_sent_its_report_says_so_whatever_else_the_window_holds() {
    let windows = [vec![], vec![from_agent("subagent_report", "run", "BLUE")], vec![from_agent("subagent_report_lost", "run", "")]];
    for other in windows {
        let items: Vec<RowItem> = std::iter::once(run("RED", "toolu_hb")).chain(other).collect();
        let rows = projected(&items);
        let line = spec(&rows, "run");
        assert!(!line.opens);
        assert_eq!(line.resumed_run_id, "run");
        assert!(line.status_line.ends_with("report sent as a message"), "{}", line.status_line);
    }
}

#[test]
fn a_run_without_the_mark_opens_as_before_although_a_report_row_has_the_same_words() {
    let rows = projected(&[run("RED", ""), from_agent("subagent_report", "run", "RED")]);
    let line = spec(&rows, "run");
    assert!(line.opens && line.resumed_run_id.is_empty());
    assert!(!line.status_line.contains("report sent"), "{}", line.status_line);
}
