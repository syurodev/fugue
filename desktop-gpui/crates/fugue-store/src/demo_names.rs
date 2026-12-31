//! An answer that names files by their names alone (FUG-710), for the demo and the tests of a press on one. The names
//! are made up.

use fugue_hostlink::pb::transcript::{
    TranscriptFileRefAnnotation, TranscriptGroupEntry, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec,
    TranscriptTextAnnotations, TranscriptWorkGroup,
};
use fugue_hostlink::{Found, FoundPath, Handle, RowsWindow};
use gpui::Context;

use crate::demo_rows::{message, row, words};
use crate::live::LiveState;
use crate::rows_model::RowsState;
use crate::Transcript;

/// The names the demo answer shows: two files, one, none and one the host is not sure of.
const NAMES: [&str; 4] = ["2026-12-31-example.md", "example.patch", "missing.md", "elsewhere.md"];

/// What the demo's host finds for `name` asked from `root`. A test names the others.
pub(crate) fn found(root: &str, name: &str) -> Found {
    let at = |root: &str, path: String| FoundPath { root_name: root.to_owned(), path };
    let here = |folder: &str| at(root, format!("{folder}/docs/plans/{name}"));
    let files = match name {
        "2026-12-31-example.md" => vec![here("some-service"), here("other-service")],
        "example.patch" | "elsewhere.md" | "cut.md" => vec![here("some-service")],
        "two.md" => vec![at("other-root", name.to_owned())],
        "missing.md" | "unfinished.md" => Vec::new(),
        // Nothing outside the roots is searched for.
        _ if name.starts_with('/') => Vec::new(),
        _ => vec![at(root, name.to_owned())],
    };
    Found { files, truncated: name == "cut.md", unfinished: name == "unfinished.md", confirm: name == "elsewhere.md" }
}

/// Each name is a paragraph of its own, so that a test can tell their links apart. A tool's row follows.
fn window() -> RowsWindow {
    let paragraphs = NAMES.map(|name| format!("`{name}`")).join("\n\n");
    let text = format!("{paragraphs}\n\nThe files are in `some-service/docs/plans/`.");
    let listed = |name: &str| {
        let start = text.find(name).unwrap_or_default();
        let range = (start as u32, (start + name.len()) as u32);
        TranscriptFileRefAnnotation {
            kind: "code".into(),
            start: range.0,
            end: range.1,
            text: name.into(),
            path: name.into(),
            ..Default::default()
        }
    };
    let notes = TranscriptTextAnnotations { file_refs: NAMES.map(listed).into(), ..Default::default() };
    let mut answer = message("names", 1, words(&text, "14:40", true));
    answer.spec = Some(TranscriptRowSpec { verb: "message".into(), annotations: Some(notes), ..Default::default() });
    let read = TranscriptRowItem {
        item_id: "names-read".into(),
        revision: 1,
        sequence: 2,
        spec: Some(TranscriptRowSpec {
            verb: "read".into(),
            label: "Read".into(),
            object: "missing.md".into(),
            path: "missing.md".into(),
            ..Default::default()
        }),
        message: None,
    };
    let entry = TranscriptGroupEntry { key: "names-read".into(), item_id: "names-read".into(), ..Default::default() };
    let group = TranscriptWorkGroup { header: "1 step".into(), open_by_default: true, entries: vec![entry], ..Default::default() };
    let work = TranscriptRowRecord { key: "names-work".into(), r#type: "work".into(), group: Some(group), ..Default::default() };
    RowsWindow {
        rows: vec![row("names", "assistant", ""), work],
        items: vec![answer, read],
        has_more: false,
        next_before_sequence: 0,
        sequence: 2,
        start_sequence: 1,
        end_sequence: 2,
        partial_turn: false,
    }
}

impl Transcript {
    /// Shows the answer in the demo's transcript of `session_id`.
    pub fn demo_names(&mut self, session_id: &str, cx: &mut Context<Self>) {
        // Over the demo's generated turns or an earlier window: a window is taken only by a list just asked for.
        let live = self.live.get_or_insert_with(|| LiveState::new(Handle::closed(), RowsState::default()));
        drop(live.rows.select(None));
        // The generated stream stops: it would go on appending to this answer. Its 8 ms tick also counts real time,
        // so a test that moves the clock on far draws a longer list at every tick and hardly ends.
        self.timers.clear();
        self.seed(session_id, window(), cx);
    }
}
