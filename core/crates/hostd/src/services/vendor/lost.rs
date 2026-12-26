//! What a process that is gone left not ended, and the journal of a session that has no actor.

use fugue_platform::errcode::Error;
use fugue_vendorstore::Session as Record;
use fugue_vendorstore::{Event, Item as StoreItem, StoredItem, VendorStore};

use super::failure::{public, state_refused, Failed};
use super::VendorSessions;

impl VendorSessions {
    /// Marks unknown what a recovered session was running. The caller has confirmed that its
    /// process tree is gone. A session with nothing left running is not written to.
    pub(super) async fn settle_recovered(&self, session: &str) -> Result<(), Failed> {
        let records = self.transcripts.records();
        let events = lost_runs(records, session).await.map_err(|err| public(&err))?;
        if events.is_empty() {
            return Ok(());
        }
        self.transcripts.register_session(session).map_err(|err| public(&err))?;
        let info = records.snapshot(session).await.map_err(|err| public(&err))?;
        self.append_stopped(&info, events).await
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

/// What marks unknown everything of `session` that its gone process left not ended.
pub(super) async fn lost_runs(records: &VendorStore, session: &str) -> Result<Vec<Event>, Error> {
    let mut items = records.unsettled_items(session).await?;
    items.extend(records.unsettled_calls(session).await?);
    Ok(items.into_iter().map(lost_run).collect())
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
