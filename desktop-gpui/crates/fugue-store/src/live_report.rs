//! The host's rows of a session and the details of its items, said by a test: what the transcript draws as a turn goes on, with no link behind it.

use fugue_hostlink::{ItemDetail, Live, RowsUpdate, RowsWindow};
use gpui::Context;

use crate::rows_model::Read;
use crate::transcript::Transcript;
use crate::{TranscriptRowItem, TranscriptRowRecord};

impl Transcript {
    /// The rows of `session_id` are now `rows`: its first window, or a later read of its tail.
    pub fn report_rows(&mut self, session_id: &str, rows: Vec<TranscriptRowRecord>, items: Vec<TranscriptRowItem>, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        let first = if live.rows.session() == Some(session_id) {
            live.rows.on_live(session_id, Live::State)
        } else {
            live.rows.select(Some(session_id.to_owned()))
        };
        let tag = first.reads.iter().find_map(|read| if let Read::Rows { tag, .. } = read { Some(*tag) } else { None });
        let Some(tag) = tag else { return };
        // Later than what is held, so it is not taken for an older answer.
        let end = items.iter().map(|item| item.sequence).max().unwrap_or(0).max(rows.len() as u64);
        let window = RowsWindow {
            rows,
            items,
            has_more: false,
            next_before_sequence: 0,
            sequence: end,
            start_sequence: 1,
            end_sequence: end,
            partial_turn: false,
        };
        let step = live.rows.on_window(session_id, tag, Ok(Box::new(window)));
        self.finish(step, cx);
    }

    /// The host answered the read of an open item with `detail`.
    pub fn report_detail(&mut self, session_id: &str, detail: ItemDetail, cx: &mut Context<Self>) {
        let (session_id, item_id) = (session_id.to_owned(), detail.item_id.clone());
        self.apply_rows(RowsUpdate::Detail { session_id, item_id, full: false, result: Ok(Box::new(detail)) }, cx);
    }
}
