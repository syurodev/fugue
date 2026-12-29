//! The demo of what subagents send to the session (FUG-677): `FUGUE_DEMO=1 FUGUE_DEMO_ROWS=1 FUGUE_DEMO_REPORTS=1`. A
//! finished run's row (one the demo's subagent list holds), the report it handed back, a message of another agent and a report
//! the locked vault did not keep. The words are made up.

use fugue_hostlink::pb::transcript::{
    transcript_row_spec::Detail, TranscriptGroupEntry, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec,
    TranscriptSubagentReportRow, TranscriptWorkGroup,
};
use fugue_hostlink::{DetailBody, DetailLabels, DetailText, ItemDetail, RowsWindow};

use crate::demo_rows::{message, row, words};

fn report(id: &str, sequence: u64, detail: TranscriptSubagentReportRow) -> TranscriptRowItem {
    let spec = TranscriptRowSpec { opens: id != "r2", detail: Some(Detail::Report(detail)), ..Default::default() };
    TranscriptRowItem { item_id: id.into(), revision: 1, sequence, spec: Some(spec), message: None }
}

pub(crate) fn window() -> RowsWindow {
    let run = TranscriptRowItem {
        item_id: "s1".into(),
        revision: 1,
        sequence: 3,
        spec: Some(TranscriptRowSpec {
            verb: "subagent".into(),
            label: "Delegated".into(),
            object: "Check vault lock gating".into(),
            resumed_run_id: "demo-sub-5".into(),
            status_line: "Finished \u{00b7} 2 steps \u{00b7} 6s \u{00b7} report sent as a message".into(),
            ..Default::default()
        }),
        message: None,
    };
    let group = TranscriptWorkGroup {
        item_ids: vec!["s1".into()],
        header: "Worked for 2s".into(),
        open_by_default: true,
        entries: vec![TranscriptGroupEntry { key: "s1".into(), item_id: "s1".into(), ..Default::default() }],
        ..Default::default()
    };
    let handed = TranscriptSubagentReportRow {
        title: "Subagent report".into(),
        sender: "general-purpose \u{00b7} Check vault lock gating".into(),
        run_id: "demo-sub-5".into(),
        open_label: "Open subagent".into(),
        ..Default::default()
    };
    let asked = TranscriptSubagentReportRow { title: "Agent message".into(), sender: "reviewer".into(), ..Default::default() };
    let lost = TranscriptSubagentReportRow {
        title: "A subagent's report was not kept because the vault was locked.".into(),
        ..Default::default()
    };
    let rows = vec![
        row("u1", "user", ""),
        row("a1", "assistant", ""),
        TranscriptRowRecord { key: "work:s1".into(), r#type: "work".into(), group: Some(group), ..Default::default() },
        row("a2", "assistant", "Sonnet 5.5 \u{00b7} 2.4s"),
        row("r1", "other", ""),
        row("a3", "assistant", "Sonnet 5.5 \u{00b7} 3.0s"),
        row("m1", "other", ""),
        row("a4", "assistant", "Sonnet 5.5 \u{00b7} 1.1s"),
        row("r2", "other", ""),
    ];
    let items = vec![
        message("u1", 1, words("Check that every send respects the vault lock.", "14:32", true)),
        message("a1", 2, words("I will ask a subagent to check it.", "14:32", true)),
        run,
        message("a2", 4, words("It runs in the background. I will report when it ends.", "14:32", true)),
        report("r1", 5, handed),
        message("a3", 6, words("The subagent found one path that does not check the lock.", "14:33", true)),
        report("m1", 7, asked),
        message("a4", 8, words("I will look at the retry path first.", "14:34", true)),
        report("r2", 9, lost),
    ];
    RowsWindow {
        rows,
        items,
        has_more: false,
        next_before_sequence: 0,
        sequence: 9,
        start_sequence: 1,
        end_sequence: 9,
        partial_turn: false,
    }
}

/// What the demo's two rows open to, standing in for the host's answers.
pub(crate) fn details() -> [ItemDetail; 2] {
    let report = "Two paths read the vault:\n\n1. session/turns.rs, in steer()\n2. composer/send_now.rs, in the retry path\n\nThe second does not check the lock. I changed nothing.\n\nWhat I read:\n\n- session/turns.rs: send() and steer() ask the vault first.\n- composer/send_now.rs: the retry path reuses the call it kept.\n- composer/queue.rs: a held prompt is dropped on a lock.\n- composer/start.rs: a start checks before it spawns.\n- session/resume.rs: a resume checks before it spawns.\n\nWhat I did not check: the other vendors, the macOS build, the queue after a restart.";
    let message = "The retry path also runs after a restart. Please check that before you change it.";
    [("r1", report), ("m1", message)].map(|(id, text)| ItemDetail {
        item_id: id.into(),
        revision: 1,
        content_locked: false,
        locked_note: String::new(),
        title: String::new(),
        reason: String::new(),
        labels: DetailLabels { copy: "Copy".into(), copied: "Copied".into(), wrap: "Wrap lines".into() },
        cut: None,
        input: None,
        body: Some(DetailBody::Text(DetailText { label: "Output".into(), text: text.into() })),
    })
}
