//! An answer that names files by their names alone (FUG-710), for the demo and the tests of a press on one. The names
//! are made up.

use fugue_hostlink::pb::transcript::{TranscriptFileRefAnnotation, TranscriptRowSpec, TranscriptTextAnnotations};
use fugue_hostlink::{Handle, RowsWindow};
use gpui::Context;

use crate::demo_rows::{message, row, words};
use crate::live::LiveState;
use crate::rows_model::RowsState;
use crate::Transcript;

/// The names the demo answer shows: the menu of two files, one file and none.
const NAMES: [&str; 3] = ["2026-12-31-example.md", "example.patch", "missing.md"];

/// What the demo's host finds for `name`.
pub(crate) fn found(name: &str) -> Vec<String> {
    match NAMES.iter().position(|known| *known == name) {
        Some(0) => ["some-service", "other-service"].map(|service| format!("{service}/docs/plans/{name}")).into(),
        Some(2) => Vec::new(),
        Some(_) => vec![format!("some-service/docs/plans/{name}")],
        None => vec![name.to_owned()],
    }
}

/// Each name is a paragraph of its own, so that a test can tell their links apart.
fn window() -> RowsWindow {
    let text = format!("`{}`\n\n`{}`\n\n`{}`\n\nThe files are in `some-service/docs/plans/`.", NAMES[0], NAMES[1], NAMES[2]);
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
    RowsWindow {
        rows: vec![row("names", "assistant", "")],
        items: vec![answer],
        has_more: false,
        next_before_sequence: 0,
        sequence: 1,
        start_sequence: 1,
        end_sequence: 1,
        partial_turn: false,
    }
}

impl Transcript {
    /// Shows the answer in the demo's transcript of `session_id`.
    pub fn demo_names(&mut self, session_id: &str, cx: &mut Context<Self>) {
        // Over the demo's generated turns or an earlier window: a window is taken only by a list just asked for.
        let live = self.live.get_or_insert_with(|| LiveState::new(Handle::closed(), RowsState::default()));
        drop(live.rows.select(None));
        self.seed(session_id, window(), cx);
    }
}
