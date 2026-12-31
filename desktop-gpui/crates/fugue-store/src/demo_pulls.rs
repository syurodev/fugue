//! The demo of the rows about pull requests (FUG-717): `FUGUE_DEMO=1 FUGUE_DEMO_ROWS=1 FUGUE_DEMO_PULLS=1`. One row in
//! each state and one the session's data says nothing of. The words are made up.

use fugue_hostlink::pb::transcript::{transcript_row_spec::Detail, TranscriptCodeChangeRow, TranscriptRowItem, TranscriptRowSpec};
use fugue_hostlink::{PullRequest, PullState, RowsWindow};

use crate::demo_rows::row;

const REPO: &str = "example-org/demo-app";

/// The number of each row, and the state told for it; the last is told of by nothing.
const ROWS: [(u32, Option<PullState>); 5] =
    [(41, Some(PullState::Open)), (38, Some(PullState::Merged)), (36, Some(PullState::Closed)), (43, Some(PullState::Draft)), (45, None)];

fn item(sequence: u64, number: u32) -> TranscriptRowItem {
    let detail = TranscriptCodeChangeRow {
        text: format!("Opened pull request {REPO} #{number}"),
        link: format!("https://github.com/{REPO}/pull/{number}"),
        open_label: "Open".into(),
    };
    let spec = TranscriptRowSpec { detail: Some(Detail::CodeChange(detail)), ..Default::default() };
    TranscriptRowItem { item_id: format!("p{number}"), revision: 1, sequence, spec: Some(spec), message: None }
}

pub(crate) fn window() -> RowsWindow {
    let items: Vec<_> = (1..).zip(ROWS).map(|(sequence, (number, _))| item(sequence, number)).collect();
    let rows = items.iter().map(|item| row(&item.item_id, "other", "")).collect();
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

pub(crate) fn pulls() -> Vec<PullRequest> {
    let told = ROWS.into_iter().filter_map(|(number, state)| Some((number, state?)));
    told.map(|(number, state)| PullRequest { repo: REPO.into(), number, state, ..Default::default() }).collect()
}
