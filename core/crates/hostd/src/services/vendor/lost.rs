//! What a process that is gone left not ended, and the journal of a session that has no actor.

use fugue_platform::errcode::Error;
use fugue_transcript::MESSAGE_DELIVERY_UNKNOWN;
use fugue_vendorstore::Session as Record;
use fugue_vendorstore::{Event, Item as StoreItem, StoredItem, VendorStore};

use super::failure::{public, state_refused, Failed};
use super::VendorSessions;

impl VendorSessions {
    /// Marks unknown what a recovered session was running. The caller has confirmed that its
    /// process tree is gone. A session with nothing left running is not written to.
    pub(super) async fn settle_recovered(&self, session: &str) -> Result<(), Failed> {
        let records = self.transcripts.records();
        let events = lost_runs(records, session, 0).await.map_err(|err| public(&err))?;
        if events.is_empty() {
            return Ok(());
        }
        self.append_recovered(session, events).await
    }

    /// Appends what the start of the host found lost. It is no activity of the session.
    async fn append_recovered(&self, session: &str, events: Vec<Event>) -> Result<(), Failed> {
        self.transcripts.register_session(session).map_err(|err| public(&err))?;
        let info = self.transcripts.records().snapshot(session).await.map_err(|err| public(&err))?;
        let events = events.into_iter().map(|event| Event { quiet: true, ..event }).collect();
        self.append_stopped(&info, events).await
    }

    /// Settles only the messages of a session held back: what it ran may run on, but what it has
    /// not taken is not known to reach it any more.
    pub(super) async fn settle_waiting(&self, session: &str) -> Result<(), Failed> {
        let records = self.transcripts.records();
        let events = lost_messages(records, session, 0).await.map_err(|err| public(&err))?;
        if events.is_empty() {
            return Ok(());
        }
        self.append_recovered(session, events).await
    }

    /// Appends to the journal of a session that has no actor, and tells the readers of each event.
    pub(super) async fn append_stopped(&self, info: &Record, events: Vec<Event>) -> Result<(), Failed> {
        let records = self.transcripts.records();
        let mut sequence = info.last_sequence;
        for event in events {
            let notify = !event.state.is_empty();
            sequence = records.append(&info.id, sequence, event).await.map_err(|err| public(&err))?;
            if notify {
                self.publish_changes().await;
            }
            self.transcripts.publish_committed(&info.id, sequence).await.map_err(|_| state_refused())?;
        }
        Ok(())
    }
}

/// What marks unknown everything of `session` that its gone process left not ended. `after` is a
/// sequence up to which the session is known to be settled: its own tool calls and its waiting
/// messages at or before it are not read. Zero reads all, as whoever knows nothing must.
pub(super) async fn lost_runs(records: &VendorStore, session: &str, after: i64) -> Result<Vec<Event>, Error> {
    let mut items = records.unsettled_items(session).await?;
    items.extend(records.unsettled_calls(session, after).await?);
    let mut events: Vec<Event> = items.into_iter().map(lost_run).collect();
    events.extend(lost_messages(records, session, after).await?);
    Ok(events)
}

/// What was handed to the process and never said to be taken goes to the end, as not known to be
/// delivered.
async fn lost_messages(records: &VendorStore, session: &str, after: i64) -> Result<Vec<Event>, Error> {
    let waiting = records.waiting_messages(session, after).await?;
    if waiting.is_empty() {
        return Ok(Vec::new());
    }
    let newest = records.session_turns(session).await?.pop().map(|turn| turn.id);
    let moved = |message: StoredItem| {
        let turn = newest.clone().unwrap_or_else(|| message.turn_id.clone());
        moved_message(message, turn, MESSAGE_DELIVERY_UNKNOWN)
    };
    Ok(waiting.into_iter().map(moved).collect())
}

/// The event that takes a message out of its place and puts it where the event stands, under `turn`.
pub(super) fn moved_message(stored: StoredItem, turn: String, status: &str) -> Event {
    let mut metadata = stored.metadata;
    status.clone_into(&mut metadata.status);
    let mut updated = Event::new("TranscriptItemUpdated");
    updated.moves = true;
    updated.item =
        Some(StoreItem { metadata, id: stored.id, turn_id: turn, kind: stored.kind, revision: stored.revision, content: None, raw: None });
    updated
}

/// The event that marks unknown one run whose process is gone.
fn lost_run(stored: StoredItem) -> Event {
    let mut metadata = stored.metadata;
    "unknown".clone_into(&mut metadata.status);
    let mut updated = Event::new("TranscriptItemUpdated");
    updated.item = Some(StoreItem {
        metadata,
        id: stored.id,
        turn_id: stored.turn_id,
        kind: stored.kind,
        revision: stored.revision,
        content: None,
        raw: None,
    });
    updated
}
