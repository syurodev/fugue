//! What a process that is gone left not ended.

use fugue_platform::errcode::Error;
use fugue_vendorstore::{Event, Item as StoreItem, StoredItem, VendorStore};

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
