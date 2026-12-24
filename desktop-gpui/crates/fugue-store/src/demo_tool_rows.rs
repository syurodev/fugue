//! Opened tool rows for the host-shaped demo (`FUGUE_DEMO_TOOLS=1`, FUG-610): a command with its output, a diff, a
//! list of found lines and a reply whose code has a long line, so selecting and copying them can be seen without a
//! host. The words are made up here, standing in for the host's.

use fugue_hostlink::pb::transcript::{
    TranscriptGroupEntry, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec, TranscriptWorkGroup,
};
use fugue_hostlink::{
    DetailBody, DetailEntry, DetailLabels, DiffBody, DiffFile, DiffHunk, DiffLine, DiffLineKind, EntriesBody, ItemDetail, RowsWindow,
    TerminalBody, TerminalSpan,
};
use gpui::Context;

use crate::demo_rows::{message, row, words};
use crate::transcript::Transcript;

const REPLY: &str = "The command failed once. The rebuild line is long:\n\n```sh\ncargo build --manifest-path desktop-gpui/Cargo.toml --package fugue-app --features shots --target-dir /tmp/a/rather/long/path/that/does/not/fit --jobs 12\n```\n\nThe split skips an empty part now.\n\nRun the tests again before you merge.\n\nThe fences are read the same way as before.\n\nNothing else changed in the store.";

fn tool(id: &str, sequence: u64, label: &str, object: &str) -> TranscriptRowItem {
    TranscriptRowItem {
        item_id: id.into(),
        revision: 1,
        sequence,
        spec: Some(TranscriptRowSpec {
            verb: "ran".into(),
            label: label.into(),
            object: object.into(),
            opens: true,
            // A failed row is open without a click.
            result_danger: true,
            ..Default::default()
        }),
        message: None,
    }
}

fn detail(id: &str, body: DetailBody) -> ItemDetail {
    ItemDetail {
        item_id: id.into(),
        revision: 1,
        content_locked: false,
        locked_note: String::new(),
        title: "Command".into(),
        reason: String::new(),
        labels: DetailLabels { copy: "Copy".into(), copied: "Copied".into(), wrap: "Wrap".into() },
        cut: None,
        input: None,
        body: Some(body),
    }
}

fn details() -> Vec<ItemDetail> {
    let output = "running 3 tests\n    test parse ... ok\n    test split ... FAILED\nerror: 1 test failed".to_owned();
    let red = output.find("FAILED").map_or(0, |at| at as u32);
    let terminal = TerminalBody {
        command_prefix: "$ ".into(),
        command: "cargo test -p fugue-store".into(),
        spans: vec![TerminalSpan { start: red, end: red + 6, fg: 2, bold: true, dim: false }],
        output,
    };
    let line = |kind, text: &str, old_line, new_line| DiffLine { kind, text: text.into(), old_line, new_line };
    let diff = DiffBody {
        files: vec![DiffFile {
            path: "src/split.rs".into(),
            old_path: String::new(),
            added: 2,
            removed: 1,
            hunks: vec![DiffHunk {
                header: "@@ -8,3 +8,4 @@ fn split".into(),
                old_start: 8,
                new_start: 8,
                lines: vec![
                    line(DiffLineKind::Context, "    let mut parts = Vec::new();", 8, 8),
                    line(DiffLineKind::Del, "    parts.push(text);", 9, 0),
                    line(DiffLineKind::Add, "    if !text.is_empty() {", 0, 9),
                    line(DiffLineKind::Add, "        parts.push(text);", 0, 10),
                ],
            }],
        }],
    };
    let entry = |path: &str, line| DetailEntry { path: path.into(), line };
    let found = EntriesBody {
        entries: vec![entry("src/split.rs", 12), entry("src/fences.rs", 40), entry("README.md", 0)],
        total: 3,
        note: String::new(),
    };
    vec![detail("x1", DetailBody::Terminal(terminal)), detail("x2", DetailBody::Diff(diff)), detail("x3", DetailBody::Entries(found))]
}

fn window() -> RowsWindow {
    let items = vec![
        message("u1", 1, words("Run the store tests.", "14:32", true)),
        tool("x1", 2, "Ran", "cargo test -p fugue-store"),
        tool("x2", 3, "Edited", "src/split.rs"),
        tool("x3", 4, "Searched", "parts.push"),
        message("a1", 5, words(REPLY, "14:33", true)),
    ];
    let ids = ["x1", "x2", "x3"];
    let group = TranscriptWorkGroup {
        item_ids: ids.map(String::from).to_vec(),
        header: "Worked for 4s".into(),
        open_by_default: true,
        entries: ids.map(|id| TranscriptGroupEntry { key: id.into(), item_id: id.into(), ..Default::default() }).to_vec(),
        ..Default::default()
    };
    let work = TranscriptRowRecord { key: "work:x1".into(), r#type: "work".into(), group: Some(group), ..Default::default() };
    let rows = vec![row("u1", "user", ""), work, row("a1", "assistant", "")];
    RowsWindow {
        rows,
        items,
        has_more: false,
        next_before_sequence: 0,
        sequence: 5,
        start_sequence: 1,
        end_sequence: 5,
        partial_turn: false,
    }
}

impl Transcript {
    pub(crate) fn seed_demo_tools(&mut self, session_id: &str, cx: &mut Context<Self>) {
        self.seed(session_id, window(), cx);
        for detail in details() {
            let Some(live) = self.live.as_mut() else { return };
            let id = detail.item_id.clone();
            let step = live.rows.on_detail(session_id, &id, false, Ok(Box::new(detail)));
            self.finish(step, cx);
        }
    }
}
