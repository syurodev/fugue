//! What the actor writes: events at the expected sequence and the transcript items.

use fugue_transcript::{Content, Item, Kind, Metadata};
use fugue_vendor_contract::Activity;
use fugue_vendorstore::Event;

use super::actor::{Actor, Fault, SESSION_CLOSED, TURN_ENDED};
use crate::config::LogLevel;

impl Actor {
    /// Appends one event and publishes it. Every turn end passes here, so the turn diff is
    /// recorded once, before the turn is marked ended.
    pub(super) async fn append(&mut self, event: Event) -> Result<(), Fault> {
        if event.kind == TURN_ENDED {
            self.record_turn_diff(&event.turn_id).await;
            // Nothing of the turn stays live except the subagents detached from it.
            self.activity = Activity { background_agents: self.activity.background_agents, ..Activity::default() };
            self.host.activity.set(&self.info.id, self.activity.clone());
        }
        let notify = !event.state.is_empty() || event.kind == SESSION_CLOSED;
        let kind = event.kind.clone();
        let records = self.host.transcripts.records();
        let at = records.append(&self.info.id, self.sequence, event).await.map_err(|err| Fault::write("append", &kind, &err))?;
        // Committed: a failed publish must not leave the stop record with a stale sequence.
        self.sequence = at;
        if notify {
            self.host.publish_changes().await;
        }
        let published = self.host.transcripts.publish_committed(&self.info.id, at).await;
        published.map_err(|err| Fault::write("publish_event", &kind, &err))
    }

    /// Stores a new item. While the vault is locked its content is dropped, not kept.
    pub(super) async fn record(&mut self, mut item: Item) -> Result<(), Fault> {
        if !self.unlocked() {
            strip(&mut item);
        }
        let recorded = self.host.transcripts.record_item(&self.info.id, self.sequence, &item, &[]).await;
        recorded.map_err(|err| Fault::write("record_item", item.kind.as_str(), &err))?;
        self.sequence += 1;
        Ok(())
    }

    /// The turn's changes, then the notice of its secret scan, both before its end is appended.
    async fn record_turn_diff(&mut self, turn: &str) {
        let Some(baseline) = self.baselines.remove(turn) else { return };
        let ended = self.host.snapshots.end(&self.info.id, turn, baseline).await;
        let content = ended.content.map(Content::TurnDiff);
        self.record_of_turn(turn, Kind::TurnDiff, Metadata::TurnDiff(ended.metadata), content).await;
        if let Some((metadata, content)) = ended.notice {
            self.record_of_turn(turn, Kind::Notice, Metadata::Notice(metadata), Some(Content::Notice(content))).await;
        }
    }

    /// Stores an item the turn's end does not wait on: a failure is logged.
    async fn record_of_turn(&mut self, turn: &str, kind: Kind, metadata: Metadata, content: Option<Content>) {
        let Some(item) = self.item(turn, kind, metadata, content) else {
            return self.log(LogLevel::Warn, &format!("the {} item could not get an identity", kind.as_str()));
        };
        if self.record(item).await.is_err() {
            self.log(LogLevel::Warn, &format!("the {} item was not recorded", kind.as_str()));
        }
    }

    /// A new item of this session; `None` when no identity could be made.
    pub(super) fn item(&self, turn: &str, kind: Kind, metadata: Metadata, content: Option<Content>) -> Option<Item> {
        let id = self.host.ids.new_id().ok()?;
        Some(Item {
            id,
            session_id: self.info.id.clone(),
            turn_id: turn.to_owned(),
            kind,
            seq: 0,
            revision: 0,
            created_at: None,
            updated_at: None,
            raw_ref: String::new(),
            content_truncated: false,
            raw_truncated: false,
            content_original_size: 0,
            raw_original_size: 0,
            metadata: Some(metadata),
            content,
        })
    }

    /// Takes the baseline of `turn`, waiting no longer than the cap.
    pub(super) fn track(&mut self, turn: &str, baseline: Option<String>) {
        self.turns.insert(turn.to_owned());
        self.baselines.insert(turn.to_owned(), baseline);
        self.host.snapshots.track(&self.info.id, turn, &self.cwd);
    }
}

/// Removes everything protected from an item.
pub(super) fn strip(item: &mut Item) {
    item.content = None;
    item.content_truncated = false;
    item.content_original_size = 0;
    item.raw_truncated = false;
    item.raw_original_size = 0;
}
