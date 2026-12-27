//! The durable `workitems` topic: the items changed last with the journal position of that read,
//! and catch-up from the journal. An event names what changed, never a title or a text; a title a
//! tracker gave goes into the snapshot through `shown`. The port of `workitems_topic.go`.
//!
//! Callers: the work item service.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::SystemTime;

use fugue_platform::errcode::{Code, Error};
use fugue_vault::{State, Vault};
use fugue_workitems::{change_kind, Change, ChangesError, EventSink, TopicSnapshot, WorkItemSummary, WorkItems};
use futures::future::BoxFuture;
use jiff::Timestamp;
use serde::Serialize;

use super::shown::shown;
use crate::config::LogLevel;
use crate::events::{DurableTopic, Event, EventHub};
use crate::log::HostLogger;
use crate::services::gojson;
use crate::services::transcript::Masker;

pub(super) const TOPIC: &str = "workitems";

const KINDS: [&str; 11] = [
    change_kind::CREATED,
    change_kind::SNAPSHOT_UPDATED,
    change_kind::LINKED,
    change_kind::LINK_DISMISSED,
    change_kind::ROOTS_UPDATED,
    change_kind::STEPS_UPDATED,
    change_kind::NOTE_UPDATED,
    change_kind::STATUS_UPDATED,
    change_kind::ARCHIVED,
    change_kind::RESTORED,
    change_kind::PR_UPDATED,
];

/// The event type of a stored kind; `None` for one this version does not know.
fn event_type(kind: &str) -> Option<&'static str> {
    KINDS.into_iter().find(|known| *known == kind)
}

#[derive(Serialize)]
struct Changed<'a> {
    item_id: &'a str,
    workspace_id: &'a str,
    kind: &'a str,
    at: String,
}

#[derive(Serialize)]
struct Item<'a> {
    item_id: &'a str,
    kind: &'static str,
    key: &'a str,
    workspace_id: &'a str,
    status_category: &'static str,
    archived: bool,
    updated_at: String,
    #[serde(skip_serializing_if = "str::is_empty")]
    title: Cow<'a, str>,
}

#[derive(Serialize)]
struct Snapshot<'a> {
    vault_locked: bool,
    items: Vec<Item<'a>>,
}

fn marshal(value: &impl Serialize) -> Result<Vec<u8>, Error> {
    gojson::marshal(value).map_err(|_| Error::new(Code::Internal, "marshal a work item event"))
}

/// As Go writes a time: RFC 3339 in UTC, with no more of a fraction than there is.
fn stamp(at: SystemTime) -> Result<String, Error> {
    let at = Timestamp::try_from(at).map_err(|_| Error::new(Code::Internal, "marshal a work item event"))?;
    Ok(at.to_string())
}

fn event(change: &Change) -> Result<Option<Event>, Error> {
    let Some(kind) = event_type(&change.kind) else { return Ok(None) };
    let payload = marshal(&Changed { item_id: &change.item_id, workspace_id: &change.workspace_id, kind, at: stamp(change.at)? })?;
    Ok(Some(Event::new(kind, payload).at(change.sequence)))
}

fn item<'a>(item: &'a WorkItemSummary, locked: bool, mask: &dyn Masker) -> Result<Item<'a>, Error> {
    let fetched = item.snapshot.as_ref().map_or("", |snapshot| snapshot.title.as_str());
    let title = match item.title.is_empty() {
        true => Cow::Owned(shown(fetched, mask, false)),
        false => Cow::Borrowed(item.title.as_str()),
    };
    Ok(Item {
        item_id: &item.item_id,
        kind: item.kind.as_str(),
        key: item.key(),
        workspace_id: &item.workspace_id,
        status_category: item.status_category.as_str(),
        archived: item.archived_at.is_some(),
        updated_at: stamp(item.updated_at)?,
        title: if locked { Cow::Borrowed("") } else { title },
    })
}

fn snapshot_json(read: &TopicSnapshot, locked: bool, mask: &dyn Masker) -> Result<Vec<u8>, Error> {
    let items = read.items.iter().map(|each| item(each, locked, mask)).collect::<Result<_, _>>()?;
    marshal(&Snapshot { vault_locked: locked, items })
}

/// The snapshot of `read`, as of a locked vault unless it stayed unlocked from `under`, taken
/// before the read, until the titles were masked: a lock takes the protected values out of the
/// mask.
fn under_the_vault(read: &TopicSnapshot, under: &fugue_vault::Snapshot, vault: &Vault, mask: &dyn Masker) -> Result<Vec<u8>, Error> {
    let json = snapshot_json(read, read.vault_locked, mask)?;
    // Looked at after masking.
    if under.state != State::Unlocked || vault.snapshot() != *under {
        return snapshot_json(read, true, mask);
    }
    Ok(json)
}

/// Publishes each committed change.
pub(super) struct Published {
    hub: Arc<EventHub>,
    logger: Arc<HostLogger>,
}

impl Published {
    pub(super) fn new(hub: Arc<EventHub>, logger: Arc<HostLogger>) -> Self {
        Self { hub, logger }
    }
}

impl EventSink for Published {
    fn changed(&self, change: &Change) {
        let published = event(change).and_then(|event| match event {
            Some(event) => self.hub.publish(TOPIC, event),
            None => Ok(()),
        });
        if let Err(error) = published {
            self.logger.log(LogLevel::Warn, &format!("publish a work item event: {}", error.code()));
        }
    }
}

pub(super) struct Topic(pub(super) WorkItems, pub(super) Arc<dyn Masker>, pub(super) Vault);

impl DurableTopic for Topic {
    fn snapshot(&self) -> BoxFuture<'_, Result<(Vec<u8>, u64), Error>> {
        Box::pin(async move {
            // While the values cannot be read the mask withholds every fetched title.
            let _ = self.1.ready().await;
            let under = self.2.snapshot();
            let read = self.0.topic_snapshot().await.map_err(|failure| failure.error)?;
            Ok((under_the_vault(&read, &under, &self.2, &*self.1)?, read.sequence))
        })
    }

    fn since(&self, seq: u64) -> BoxFuture<'_, Result<Option<Vec<Event>>, Error>> {
        Box::pin(async move {
            let changes = match self.0.changes_since(seq).await {
                Ok(changes) => changes,
                Err(ChangesError::TooOld) => return Ok(None),
                Err(ChangesError::Failed(failure)) => return Err(failure.error),
            };
            // A cursor of 0 passes the journal's check of what it still holds: without its first
            // change the snapshot is sent.
            if seq == 0 && changes.first().is_some_and(|change| change.sequence != 1) {
                return Ok(None);
            }
            // A kind this version does not know cannot be replayed: the snapshot is sent.
            let events: Vec<Option<Event>> = changes.iter().map(event).collect::<Result<_, _>>()?;
            Ok(events.into_iter().collect())
        })
    }
}

pub(super) fn register(hub: &EventHub, items: WorkItems, mask: Arc<dyn Masker>, vault: Vault) -> Result<(), Error> {
    hub.register_durable(TOPIC, Arc::new(Topic(items, mask, vault)))
}
