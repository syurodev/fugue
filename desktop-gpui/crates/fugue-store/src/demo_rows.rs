//! The host-shaped transcript of the demo (FUG-551): `FUGUE_DEMO=1 FUGUE_DEMO_ROWS=1` draws these rows through the same
//! path as a real host's, so the action line under messages and a running compaction's timer can be seen and
//! photographed without a host. The words are made up here, standing in for the host's.

use fugue_hostlink::pb::transcript::{
    transcript_row_spec::Detail, TranscriptCompactedRow, TranscriptGroupEntry, TranscriptMessageText, TranscriptReasoningRow,
    TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec, TranscriptWorkGroup,
};
use fugue_hostlink::{Delta, Handle, Live, RowsUpdate, RowsWindow};
use gpui::Context;

use crate::clock::Clock;
use crate::env::env_flag;
use crate::generator::Generator;
use crate::live::LiveState;
use crate::live_turn::LiveTurn;
use crate::rows_model::RowsState;
use crate::transcript::Transcript;

pub(crate) fn words(text: &str, time: &str, copy: bool) -> TranscriptMessageText {
    TranscriptMessageText {
        text: text.into(),
        time_label: time.into(),
        time_full: if time.is_empty() { String::new() } else { format!("Dec 21, 2026, {time}") },
        copy_label: if copy { "Copy markdown".into() } else { String::new() },
        copied_label: if copy { "Copied".into() } else { String::new() },
        ..Default::default()
    }
}

pub(crate) fn message(id: &str, sequence: u64, m: TranscriptMessageText) -> TranscriptRowItem {
    TranscriptRowItem {
        item_id: id.into(),
        revision: 1,
        sequence,
        spec: Some(TranscriptRowSpec { verb: "message".into(), ..Default::default() }),
        message: Some(m),
    }
}

pub(crate) fn row(id: &str, kind: &str, footer: &str) -> TranscriptRowRecord {
    TranscriptRowRecord { key: id.into(), r#type: kind.into(), item_id: id.into(), footer: footer.into(), ..Default::default() }
}

/// A thought row: its label, and the text it opens to (none for a redacted one).
pub(crate) fn thought(id: &str, sequence: u64, label: &str, text: &str, redacted: bool, streaming: bool) -> TranscriptRowItem {
    let opens = !redacted && !text.is_empty();
    let detail = TranscriptReasoningRow { label: label.into(), opens, redacted, open_by_default: streaming };
    TranscriptRowItem {
        item_id: id.into(),
        revision: 1,
        sequence,
        spec: Some(TranscriptRowSpec {
            label: label.into(),
            running: streaming,
            detail: Some(Detail::Reasoning(detail)),
            ..Default::default()
        }),
        message: opens.then(|| TranscriptMessageText { text: text.into(), streaming, ..Default::default() }),
    }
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
        sequence: 8,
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
        thought(
            "t1",
            2,
            "Thought for 4s",
            "The redraw is not a timer on the whole list.\n\nOnly a row with a running compaction needs the clock, so:\n  1. find the running rows in view\n  2. tick only while one is shown\n  3. stop when it finishes",
            false,
            false,
        ),
        message(
            "a1",
            3,
            words(
                "It redraws only while a **running compaction** is in view.\n\n- The elapsed time is `max(now, updated) - started`.\n- A finished row never ticks.\n\n> [!NOTE]\n> The timer lives in the label, so a tick repaints one line.\n\n> [!WARNING]\n> A row that is not drawn keeps no timer, so its elapsed time is read again when it comes back.\n\n$$\nelapsed = max(now, updated) - started\n$$",
                "14:33",
                true,
            ),
        ),
        message("u2", 4, words("Compact the conversation, please.", "14:35", true)),
        thought("t2", 5, "Reasoning hidden", "", true, false),
        thought("t3", 6, "Thinking", "Compaction keeps the last turns whole and folds the older ones into a summary,\nso I will start it now", false, true),
        message("a2", 7, words("Compacting now.", "14:35", true)),
        compaction,
    ];
    let mut items = items;
    let mut rows = vec![
        row("u1", "user", ""),
        row("t1", "reasoning", ""),
        row("a1", "assistant", "Sonnet 5.5 \u{00b7} 3.1s"),
        row("u2", "user", ""),
        row("t2", "reasoning", ""),
        row("t3", "reasoning", ""),
        row("a2", "assistant", ""),
        row("c1", "other", ""),
    ];
    // The streaming thought at the tail, for the live thinking tokens beside its title (FUG-559).
    if env_flag("FUGUE_DEMO_THOUGHT_TAIL", false) {
        items.truncate(6);
        rows.truncate(6);
    }
    RowsWindow {
        rows,
        items,
        has_more: false,
        next_before_sequence: 0,
        sequence: 8,
        start_sequence: 1,
        end_sequence: 8,
        partial_turn: false,
    }
}

/// Between turns with a resumed subagent still running (`FUGUE_DEMO_BACKGROUND=1`, FUG-592): the SendMessage row that
/// names it ends the transcript.
fn resumed_window() -> RowsWindow {
    let send = TranscriptRowItem {
        item_id: "s1".into(),
        revision: 1,
        sequence: 3,
        spec: Some(TranscriptRowSpec {
            verb: "called".into(),
            label: "Resumed subagent".into(),
            object: "Scan the repo for callers of the old SendMessage path".into(),
            status_line: "In background \u{00b7} 5 steps \u{00b7} 42s".into(),
            resumed_run_id: crate::demo_subagents::DEMO_RUN.into(),
            opens: true,
            ..Default::default()
        }),
        message: None,
    };
    let group = TranscriptWorkGroup {
        item_ids: vec!["s1".into()],
        header: "Worked for 1s".into(),
        open_by_default: true,
        entries: vec![TranscriptGroupEntry { key: "s1".into(), item_id: "s1".into(), ..Default::default() }],
        ..Default::default()
    };
    let rows = vec![
        row("u1", "user", ""),
        row("a1", "assistant", "Sonnet 5.5 \u{00b7} 3.1s"),
        row("u2", "user", ""),
        TranscriptRowRecord { key: "work:s1".into(), r#type: "work".into(), group: Some(group), ..Default::default() },
        row("a2", "assistant", "Sonnet 5.5 \u{00b7} 1.2s"),
    ];
    let items = vec![
        message("u1", 1, words("Find who still calls the old SendMessage path.", "14:32", true)),
        message("a1", 2, words("The subagent reported two callers. I will check the tests next.", "14:33", true)),
        message("u2", 4, words("Ask it to look at the tests too.", "14:35", true)),
        send,
        message("a2", 5, words("I asked it to continue. It runs in the background and I will report when it ends.", "14:35", true)),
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
        if env_flag("FUGUE_DEMO_ATTACHMENTS", false) {
            return Self::demo_attachments(session_id, cx);
        }
        if env_flag("FUGUE_DEMO_STATES", false) {
            return Self::demo_states(session_id, cx);
        }
        let live = LiveState::new(Handle::closed(), RowsState::default());
        let mut this = Self::build(Vec::new(), Generator::for_key(session_id), Some(live), cx);
        if env_flag("FUGUE_DEMO_TOOLS", false) {
            this.seed_demo_tools(session_id, cx);
        } else if env_flag("FUGUE_DEMO_DIAGRAMS", false) {
            this.seed(session_id, crate::demo_diagrams::window(), cx);
        } else if env_flag("FUGUE_DEMO_REPORTS", false) {
            this.seed(session_id, crate::demo_reports::window(), cx);
            for detail in crate::demo_reports::details() {
                let (session_id, item_id) = (session_id.to_owned(), detail.item_id.clone());
                this.apply_rows(RowsUpdate::Detail { session_id, item_id, full: false, result: Ok(Box::new(detail)) }, cx);
            }
        } else if env_flag("FUGUE_DEMO_PULLS", false) {
            this.seed(session_id, crate::demo_pulls::window(), cx);
            this.set_pulls(crate::demo_pulls::pulls(), cx);
        } else if env_flag("FUGUE_DEMO_NAMES", false) {
            this.demo_names(session_id, cx);
        } else if env_flag("FUGUE_DEMO_BACKGROUND", false) {
            this.seed(session_id, resumed_window(), cx);
        } else {
            this.seed(session_id, window(Clock::system().now_ms), cx);
            this.turn = Some(LiveTurn { label: "Requesting\u{2026}".into(), tokens: "1,234 thinking tokens".into() });
        }
        this
    }

    /// The reply `item_id` of the demo as written so far, over the path a host's streaming text takes.
    pub fn demo_write(&mut self, item_id: &str, text: String, cx: &mut Context<Self>) {
        let Some(session) = self.open_session().map(str::to_owned) else { return };
        let delta = Delta {
            item_id: item_id.into(),
            base_revision: 1,
            kind: fugue_hostlink::pb::transcript::TranscriptKind::AssistantMessage,
            text,
            truncated: false,
        };
        self.apply_live(&session, Live::Deltas { items: vec![delta], content_locked: false }, cx);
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
