//! The host-shaped transcript of the demo (FUG-551): `FUGUE_DEMO=1 FUGUE_DEMO_ROWS=1` draws these rows through the same
//! path as a real host's, so the action line under messages and a running compaction's timer can be seen and
//! photographed without a host. The words are made up here, standing in for the host's.

use fugue_hostlink::pb::transcript::{
    transcript_row_spec::Detail, TranscriptCompactedRow, TranscriptMessageText, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec,
};
use fugue_hostlink::{Handle, RowsWindow};
use gpui::Context;

use crate::clock::Clock;
use crate::generator::Generator;
use crate::live::LiveState;
use crate::rows_model::RowsState;
use crate::transcript::Transcript;

fn words(text: &str, time: &str, copy: bool) -> TranscriptMessageText {
    TranscriptMessageText {
        text: text.into(),
        time_label: time.into(),
        time_full: if time.is_empty() { String::new() } else { format!("Dec 21, 2026, {time}") },
        copy_label: if copy { "Copy markdown".into() } else { String::new() },
        copied_label: if copy { "Copied".into() } else { String::new() },
        ..Default::default()
    }
}

fn message(id: &str, sequence: u64, m: TranscriptMessageText) -> TranscriptRowItem {
    TranscriptRowItem {
        item_id: id.into(),
        revision: 1,
        sequence,
        spec: Some(TranscriptRowSpec { verb: "message".into(), ..Default::default() }),
        message: Some(m),
    }
}

fn row(id: &str, kind: &str, footer: &str) -> TranscriptRowRecord {
    TranscriptRowRecord { key: id.into(), r#type: kind.into(), item_id: id.into(), footer: footer.into(), ..Default::default() }
}

/// A user message, a reply with its footer, a second exchange and a compaction that started 42 seconds ago.
fn window(now_ms: i64) -> RowsWindow {
    let compacted = TranscriptCompactedRow {
        phase: "running".into(),
        label: "Compacting conversation...".into(),
        started_unix_millis: now_ms - 42_000,
        updated_unix_millis: now_ms - 42_000,
        ..Default::default()
    };
    let compaction = TranscriptRowItem {
        item_id: "c1".into(),
        revision: 1,
        sequence: 5,
        spec: Some(TranscriptRowSpec {
            label: "Compacting conversation...".into(),
            running: true,
            detail: Some(Detail::Compacted(compacted)),
            ..Default::default()
        }),
        message: None,
    };
    let items = vec![
        message("u1", 1, words("Why does the transcript redraw once a second while a compaction runs?", "14:32", true)),
        message(
            "a1",
            2,
            words(
                "It redraws only while a **running compaction** is in view.\n\n- The elapsed time is `max(now, updated) - started`.\n- A finished row never ticks.",
                "14:33",
                true,
            ),
        ),
        message("u2", 3, words("Compact the conversation, please.", "14:35", true)),
        message("a2", 4, words("Compacting now.", "14:35", true)),
        compaction,
    ];
    let rows = vec![
        row("u1", "user", ""),
        row("a1", "assistant", "Sonnet 5.5 \u{00b7} 3.1s"),
        row("u2", "user", ""),
        row("a2", "assistant", ""),
        row("c1", "other", ""),
    ];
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
    /// The demo session drawn from host-shaped rows (`FUGUE_DEMO_ROWS=1`).
    pub fn demo_host_rows(session_id: &str, cx: &mut Context<Self>) -> Self {
        let live = LiveState::new(Handle::closed(), RowsState::default());
        let mut this = Self::build(Vec::new(), Generator::for_key(session_id), Some(live), cx);
        this.seed(session_id, window(Clock::system().now_ms), cx);
        this
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_window_has_labels_a_footer_and_one_running_compaction_with_a_start() {
        let w = window(1_000_000);
        assert_eq!(w.rows.len(), w.items.len());
        let labelled = w.items.iter().filter_map(|i| i.message.as_ref()).filter(|m| !m.time_label.is_empty() && !m.copy_label.is_empty());
        assert_eq!(labelled.count(), 4);
        let running: Vec<_> = w
            .items
            .iter()
            .filter_map(|i| i.spec.as_ref())
            .filter_map(|s| match &s.detail {
                Some(Detail::Compacted(c)) if c.phase == "running" => Some(c.started_unix_millis),
                _ => None,
            })
            .collect();
        assert_eq!(running, vec![1_000_000 - 42_000]);
    }
}
