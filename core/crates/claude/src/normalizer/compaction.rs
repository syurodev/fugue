//! The compaction of a conversation: its one row, from the running status to the boundary and the CLI's summary.

use fugue_transcript::{Content, Item, Metadata, NoticeContent, NoticeMetadata};
use fugue_vendor_contract::{Observation, Update};

use super::{notice_text, records, revise, updates, Envelope, Frame, Normalizer, INFO, WARNING};
use crate::redact::cut;

const COMPACTED: &str = "Context compacted";
/// The summary kept in memory; the views cut further.
const MAX_SUMMARY_BYTES: usize = 64 * 1024;
impl Normalizer {
    /// The running "compacting" notice becomes the compacted row: one row per compaction.
    pub(super) fn compact_boundary(&mut self, frame: &Frame<'_>) -> Observation {
        let read = frame.body.obj("compact_metadata").and_then(|m| m.int("pre_tokens"));
        let Ok(tokens) = read else { return self.unsupported(&frame.env, "system/compact_boundary") };
        self.summary_due = true;
        let headline = if tokens > 0 { format!("{COMPACTED} ({tokens} tokens before)") } else { COMPACTED.to_owned() };
        // The compaction that reported its success, else the one still running.
        let running = self.status.as_ref().is_some_and(|(_, status)| status == "compacting");
        let open =
            self.compacted.take_if(|item| unbounded(item)).or_else(|| running.then(|| self.status.take()).flatten().map(|(item, _)| item));
        if let Some(mut item) = open {
            let update = revise(&mut item, |next| {
                next.metadata = Some(Metadata::Notice(notice_metadata(INFO, "compacted")));
                next.content = Some(notice_text(headline));
            });
            self.compacted = Some(item);
            return updates(vec![update]);
        }
        let item = self.notice(&frame.env, INFO, "compacted", NoticeContent { text: headline, ..Default::default() });
        self.compacted = Some(item.clone());
        records(vec![item])
    }

    /// The CLI says how a compaction ended before it sends the boundary: a success keeps the row for that one.
    pub(super) fn compaction_result(&mut self, result: &str, error: &str) -> Vec<Update> {
        if result.is_empty() || !self.status.as_ref().is_some_and(|(_, status)| status == "compacting") {
            return Vec::new();
        }
        if result != "success" {
            let said = crate::vendor_text::sanitize(self.redactor.as_ref(), error);
            // What the CLI says of a Stop, and of Send now.
            let reason = if said.contains("Request was aborted") {
                self.compaction_aborted();
                "Compaction stopped.".to_owned()
            } else {
                said
            };
            return self.failed_compaction(&reason);
        }
        self.compacted = self.status.take().map(|(item, _)| item);
        Vec::new()
    }

    /// A compaction that succeeded and got no boundary is finished all the same.
    pub(super) fn unbounded_compaction(&mut self) -> Vec<Update> {
        let Some(item) = self.compacted.as_mut().filter(|item| unbounded(item)) else { return Vec::new() };
        vec![revise(item, |next| {
            next.metadata = Some(Metadata::Notice(notice_metadata(INFO, "compacted")));
            next.content = Some(notice_text(COMPACTED));
        })]
    }

    /// The running row says why it did not finish, and stays known: the CLI answers with the reason once more.
    fn failed_compaction(&mut self, reason: &str) -> Vec<Update> {
        let Some((mut item, _)) = self.status.take_if(|(_, status)| status == "compacting") else { return Vec::new() };
        let text = if reason.is_empty() { "Compaction did not finish" } else { reason };
        let update = revise(&mut item, |next| {
            next.metadata = Some(Metadata::Notice(notice_metadata(WARNING, "compact_failed")));
            next.content = Some(notice_text(text));
        });
        // A summary still awaited belongs to the row of its own boundary.
        self.compacted = if self.summary_due { self.compacted.take() } else { Some(item) };
        vec![update]
    }

    /// Whether `turn` has a failed compaction whose answer is still to come; it is asked once.
    pub(super) fn repeats_a_failed_compaction(&mut self, turn: &str) -> bool {
        let failed = |item: &mut Item| {
            matches!(&item.metadata, Some(Metadata::Notice(metadata)) if metadata.code == "compact_failed")
                && (item.turn_id.is_empty() || item.turn_id == turn)
        };
        self.compacted.take_if(failed).is_some()
    }

    /// A compacting notice the stream never finished must not run forever.
    pub(super) fn abandoned_compaction(&mut self) -> Vec<Update> {
        let mut updates = self.unbounded_compaction();
        updates.extend(self.failed_compaction(""));
        updates
    }

    /// The CLI's own summary becomes the body of this turn's compacted notice, or of the one that waits for a turn.
    pub(super) fn compact_summary(&mut self, env: &Envelope, texts: &[String]) -> Observation {
        let joined = texts.join("\n");
        let summary = cut(self.redactor.as_ref(), &joined, MAX_SUMMARY_BYTES);
        let turn = self.current_turn();
        if let Some(item) = self.compacted.as_mut().filter(|item| item.turn_id.is_empty() || item.turn_id == turn) {
            let headline = match &item.content {
                Some(Content::Notice(c)) => c.text.split("\n\n").next().unwrap_or(COMPACTED).to_owned(),
                _ => COMPACTED.to_owned(),
            };
            let text = format!("{headline}\n\n{summary}");
            return updates(vec![revise(item, |next| next.content = Some(notice_text(text)))]);
        }
        let text = format!("{COMPACTED}\n\n{summary}");
        let item = self.notice(env, INFO, "compacted", NoticeContent { text, ..Default::default() });
        self.compacted = Some(item.clone());
        records(vec![item])
    }
}

/// A row that still reads as running: its success was reported and its boundary has not come.
fn unbounded(item: &Item) -> bool {
    matches!(&item.metadata, Some(Metadata::Notice(metadata)) if metadata.code == "status")
}

fn notice_metadata(level: &str, code: &str) -> NoticeMetadata {
    NoticeMetadata { level: level.to_owned(), code: code.to_owned(), ..NoticeMetadata::default() }
}
