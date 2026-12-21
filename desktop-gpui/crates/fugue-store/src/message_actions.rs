//! The rules of the action line under a message and of a running compaction's timer (FUG-551), with no GPUI: whether
//! a message shows a line, whether it can be copied and what is copied, how long "Copied" stays, and how a
//! compaction's elapsed time is worded. The model half (the clipboard write and the timers) is in `transcript_actions.rs`.

use fugue_hostlink::pb::transcript::TranscriptMessageText;

/// How long the host's `copied_label` replaces the copy action after a copy.
pub const COPIED_MS: i64 = 2000;
/// How often a running compaction's elapsed time is drawn again.
pub const TICK_MS: u64 = 1000;

/// The shared wording of a duration, the same rule as Go `internal/transcript/rowitem.go` `FormatDuration`:
/// under 1000 ms `max(1, ms)` and "ms"; else whole seconds rounded to the nearest, "12s", and from a minute "2m 5s".
pub fn format_duration(millis: i64) -> String {
    if millis < 1000 {
        return format!("{}ms", millis.max(1));
    }
    let seconds = (millis + 500) / 1000;
    if seconds < 60 {
        return format!("{seconds}s");
    }
    format!("{}m {}s", seconds / 60, seconds % 60)
}

/// How long a running compaction has taken: `max(now, updated) - started`. `None` when the start is unknown (0).
pub fn elapsed_ms(now_ms: i64, started_ms: i64, updated_ms: i64) -> Option<i64> {
    (started_ms > 0).then(|| (now_ms.max(updated_ms) - started_ms).max(0))
}

/// Whether the timer still ticks: the start is known and the row has run for less than `MAX_TICK_MS`.
pub fn keeps_ticking(now_ms: i64, started_ms: i64, updated_ms: i64) -> bool {
    elapsed_ms(now_ms, started_ms, updated_ms).is_some_and(|e| e < MAX_TICK_MS)
}

/// The timer a running compaction shows after the host's label.
pub fn elapsed_label(now_ms: i64, started_ms: i64, updated_ms: i64) -> Option<String> {
    elapsed_ms(now_ms, started_ms, updated_ms).map(format_duration)
}

/// Whether a message has an action line: not while it streams, and only when the host sent a time or a copy label.
pub fn has_actions(words: &TranscriptMessageText) -> bool {
    !words.streaming && (!words.time_label.is_empty() || !words.copy_label.is_empty())
}

/// The markdown a copy puts on the clipboard: the text the client holds and shows now (the whole text once "Show
/// more" read it). `None` when the host gave no copy label (streaming, empty or locked), when a deferred text has not
/// arrived yet, or when the text is empty.
pub fn copy_source<'a>(words: &TranscriptMessageText, held: Option<&'a str>) -> Option<&'a str> {
    if words.copy_label.is_empty() || words.locked || words.streaming {
        return None;
    }
    held.filter(|text| !text.is_empty())
}

/// The most a running compaction's timer ticks for: past an hour the row is probably stale, so the last value stays.
pub const MAX_TICK_MS: i64 = 60 * 60 * 1000;

/// The messages that show "Copied" now. A message leaves the set when its own 2 second task fires (`finish`), so no
/// wall clock is compared.
#[derive(Debug, Default)]
pub struct Copied {
    ids: std::collections::HashSet<String>,
}

impl Copied {
    pub fn mark(&mut self, item_id: &str) {
        self.ids.insert(item_id.to_owned());
    }

    pub fn is_copied(&self, item_id: &str) -> bool {
        self.ids.contains(item_id)
    }

    /// The 2 seconds of this message are over.
    pub fn finish(&mut self, item_id: &str) {
        self.ids.remove(item_id);
    }

    pub fn clear(&mut self) {
        self.ids.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_duration_words_match_the_shared_fixture() {
        let table: serde_json::Value =
            serde_json::from_str(include_str!("../../../../internal/transcript/testdata/format_duration.json")).unwrap();
        let cases = table["cases"].as_array().unwrap();
        assert!(cases.len() >= 10);
        for case in cases {
            let (millis, want) = (case["millis"].as_i64().unwrap(), case["want"].as_str().unwrap());
            assert_eq!(format_duration(millis), want, "{millis} ms");
        }
    }

    fn words(label: &str, copy: &str) -> TranscriptMessageText {
        TranscriptMessageText { time_label: label.into(), copy_label: copy.into(), ..Default::default() }
    }

    #[test]
    fn elapsed_is_the_later_of_now_and_updated_minus_started() {
        assert_eq!(elapsed_ms(10_000, 4_000, 0), Some(6_000));
        assert_eq!(elapsed_ms(10_000, 4_000, 12_000), Some(8_000), "a later update wins over a slow clock");
        assert_eq!(elapsed_ms(3_000, 4_000, 4_000), Some(0), "never negative");
        assert_eq!(elapsed_ms(10_000, 0, 9_000), None, "no start, no timer");
        assert_eq!(elapsed_label(70_000, 5_000, 0).as_deref(), Some("1m 5s"));
        assert_eq!(elapsed_label(70_000, 0, 0), None);
    }

    #[test]
    fn the_timer_stops_ticking_after_an_hour_and_never_ticks_without_a_start() {
        assert!(keeps_ticking(10_000, 4_000, 0));
        assert!(keeps_ticking(MAX_TICK_MS + 3_999, 4_000, 0));
        assert!(!keeps_ticking(MAX_TICK_MS + 4_000, 4_000, 0));
        assert!(!keeps_ticking(10_000, 0, 0));
        assert!(!keeps_ticking(10_000, 4_000, MAX_TICK_MS + 4_000), "a late update counts as elapsed time");
    }

    #[test]
    fn a_line_shows_unless_the_message_streams_or_has_neither_a_time_nor_a_copy_label() {
        assert!(has_actions(&words("14:32", "")));
        assert!(has_actions(&words("", "Copy markdown")));
        assert!(!has_actions(&words("", "")));
        assert!(!has_actions(&TranscriptMessageText { streaming: true, ..words("14:32", "Copy markdown") }));
    }

    #[test]
    fn copy_needs_the_hosts_label_and_a_text_the_client_holds() {
        let w = words("14:32", "Copy markdown");
        assert_eq!(copy_source(&w, Some("# hi")), Some("# hi"));
        assert_eq!(copy_source(&w, None), None, "a deferred text that has not arrived");
        assert_eq!(copy_source(&w, Some("")), None);
        assert_eq!(copy_source(&words("14:32", ""), Some("# hi")), None, "no label from the host");
        assert_eq!(copy_source(&TranscriptMessageText { locked: true, ..w.clone() }, Some("x")), None);
        assert_eq!(copy_source(&TranscriptMessageText { streaming: true, ..w }, Some("x")), None);
    }

    #[test]
    fn a_deferred_message_keeps_its_label_and_becomes_copyable_when_its_text_arrives() {
        let w = TranscriptMessageText { text_deferred: true, ..words("14:32", "Copy markdown") };
        assert!(has_actions(&w));
        assert_eq!(copy_source(&w, None), None);
        assert_eq!(copy_source(&w, Some("arrived")), Some("arrived"));
    }

    #[test]
    fn copied_ends_when_its_own_task_finishes_and_only_that_message_leaves() {
        let mut c = Copied::default();
        c.mark("a");
        c.mark("b");
        c.mark("a"); // a second copy of the same message is still one entry; its task is replaced by the caller
        assert!(c.is_copied("a") && c.is_copied("b") && !c.is_copied("z"));
        c.finish("a");
        assert!(!c.is_copied("a") && c.is_copied("b"));
        c.finish("a");
        c.clear();
        assert!(c.is_empty());
    }
}
