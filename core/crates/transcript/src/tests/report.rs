//! The row of what another agent sent, and the one place a report's text stands (FUG-677).

use crate::item::Kind;
use crate::row::{project, ProjectOptions, Projection, RowItem, RowSpec};

fn run(report: &str) -> RowItem {
    let mut item = RowItem { id: "run".into(), turn_id: "t1".into(), kind: Kind::Subagent, ..RowItem::default() };
    item.meta.status = "succeeded".into();
    item.meta.task_id = "a1".into();
    item.meta.background = true;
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
fn a_report_is_a_row_of_its_own_with_its_text_and_its_run() {
    let rows = projected(&[from_agent("subagent_report", "run", " RED ")]);
    assert_eq!((rows.rows.len(), rows.rows[0].row_type), (1, "other"));
    // Never the text of a message: no user bubble, no prompt.
    assert!(rows.messages.is_empty());
    let report = spec(&rows, "report");
    let shown = report.detail.report.as_ref().unwrap();
    assert_eq!((shown.title, shown.text.as_str(), shown.run_id.as_str(), shown.note), ("Subagent report", "RED", "run", ""));
    assert_eq!((shown.sender.as_str(), shown.open_label), ("general-purpose \u{b7} slow job", "Open subagent"));
    assert!(!report.opens && report.detail.notice.is_none());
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
fn a_locked_row_holds_no_word_of_the_agent_and_a_long_one_says_that_it_is_cut() {
    let mut item = from_agent("subagent_report", "run", "RED");
    item.locked = true;
    let shown = spec(&projected(&[item]), "report").detail.report.clone().unwrap();
    assert_eq!((shown.sender.as_str(), shown.text.as_str(), shown.locked, shown.locked_label), ("", "", true, "locked"));
    let shown = spec(&projected(&[from_agent("subagent_report", "", &"é".repeat(20_000))]), "report").detail.report.clone().unwrap();
    assert!(shown.text.len() <= 16 << 10 && !shown.note.is_empty(), "{}", shown.text.len());
}

#[test]
fn the_row_of_a_run_refers_to_its_report_and_does_not_open_to_it_again() {
    let rows = projected(&[run("RED"), from_agent("subagent_report", "run", "RED")]);
    let line = spec(&rows, "run");
    assert!(!line.opens);
    assert!(line.status_line.ends_with("report below"), "{}", line.status_line);
}

#[test]
fn the_row_of_a_run_keeps_a_result_that_no_report_row_holds() {
    // No report row, a message with the same words, another report, and nothing at all.
    let others = [vec![], vec![from_agent("agent_message", "run", "RED")], vec![from_agent("subagent_report", "run", "BLUE")]];
    for other in others {
        let items: Vec<RowItem> = std::iter::once(run("RED")).chain(other).collect();
        let rows = projected(&items);
        assert!(spec(&rows, "run").opens && !spec(&rows, "run").status_line.contains("report below"));
    }
    let rows = projected(&[run(""), from_agent("subagent_report", "run", "")]);
    assert!(!spec(&rows, "run").status_line.contains("report below"));
}
