//! The two topics of one session: `transcript:<id>` (durable: the store's sequence, the turns and
//! the open items) and `transcript-delta:<id>` (the latest view of each streaming item, from
//! memory). The port of `internal/app/transcript_topics.go`.

use std::sync::{Arc, Weak};

use fugue_platform::errcode::{Code, Error};
use fugue_vault::Snapshot;
use fugue_vendorstore::{RecordedEvent, StoredItem};
use futures::future::BoxFuture;
use futures::FutureExt;

use super::read::{values_changing, MASK_ATTEMPTS};
use super::{live, wire, Transcripts};
use crate::events::{DurableTopic, Event, DEFAULT_RING_CAP};

pub(super) const ITEM_EVENT: &str = "transcript.item";
pub(super) const STATE_EVENT: &str = "transcript.state";
pub(super) const DELTA_EVENT: &str = "transcript.delta";

/// The journal page of one read, and the most events a resume replays before it is given a
/// snapshot instead.
const EVENT_PAGE: usize = 1000;
const CATCH_UP_MAX: usize = 4000;

pub(super) fn topic(session: &str) -> String {
    format!("transcript:{session}")
}

pub(super) fn delta_topic(session: &str) -> String {
    format!("transcript-delta:{session}")
}

struct Durable {
    service: Weak<Transcripts>,
    session: String,
}

impl Durable {
    fn service(&self) -> Result<Arc<Transcripts>, Error> {
        self.service.upgrade().ok_or_else(|| Error::new(Code::Unavailable, "the host is shutting down"))
    }
}

impl DurableTopic for Durable {
    fn snapshot(&self) -> BoxFuture<'_, Result<(Vec<u8>, u64), Error>> {
        async move { self.service()?.durable_snapshot(&self.session).await }.boxed()
    }

    fn since(&self, seq: u64) -> BoxFuture<'_, Result<Option<Vec<Event>>, Error>> {
        async move { self.service()?.durable_since(&self.session, seq).await }.boxed()
    }
}

fn sequence(value: i64) -> Result<u64, Error> {
    u64::try_from(value).map_err(|_| Error::new(Code::Internal, "negative vendor sequence"))
}

impl Transcripts {
    /// Registers the topics of a session; a session already registered is left as it is.
    pub(crate) fn register_session(self: &Arc<Self>, session: &str) -> Result<(), Error> {
        let live = {
            let mut sessions = self.sessions();
            if sessions.contains_key(session) {
                return Ok(());
            }
            let live = Arc::new(live::SessionLive::default());
            sessions.insert(session.to_owned(), Arc::clone(&live));
            live
        };
        let durable = Arc::new(Durable { service: Arc::downgrade(self), session: session.to_owned() });
        self.hub.register_durable(&topic(session), durable)?;
        let service = Arc::downgrade(self);
        self.hub.register_ephemeral(&delta_topic(session), DEFAULT_RING_CAP, move || {
            let service = service.upgrade();
            Ok(service.map(|service| service.delta_snapshot(&live)).unwrap_or_default())
        })
    }

    /// Removes the session's topics, whose subscribers end with `resync_required`, and what is held
    /// about it.
    #[allow(dead_code)]
    pub(crate) fn unregister_session(&self, session: &str) {
        let live = self.sessions().remove(session);
        self.views.drop_session(session);
        self.verdicts.drop_session(session);
        self.hub.unregister(&topic(session));
        self.hub.unregister(&delta_topic(session));
        if let Some(live) = live {
            live.drop_content();
        }
    }

    /// The overview of one session; the open items carry their views while the vault is open.
    async fn durable_snapshot(&self, session: &str) -> Result<(Vec<u8>, u64), Error> {
        let (row, turns, items) = self.store.overview(session).await?;
        let at = sequence(row.last_sequence)?;
        let mut epoch = self.read_epoch().await?;
        let mut views = Vec::with_capacity(items.len());
        if epoch.is_some() {
            let mut generation = self.mask.generation();
            let mut alike = false;
            for _ in 0..MASK_ATTEMPTS {
                views.clear();
                for item in &items {
                    match self.stored_view(session, item).await {
                        Ok(view) => views.push(view),
                        Err(err) if super::locked_meanwhile(&err) => break,
                        Err(err) => return Err(err),
                    }
                }
                alike = self.masked_alike(&mut generation);
                if alike {
                    break;
                }
            }
            if !alike {
                return Err(values_changing());
            }
        }
        if !epoch.as_ref().is_some_and(|epoch| self.still(epoch)) || views.len() != items.len() {
            (epoch, views) = (None, Vec::new());
        }
        let mut views = views.into_iter();
        let items = items.iter().map(|item| wire::durable_item(item, views.next())).collect::<Result<Vec<_>, _>>()?;
        Ok((wire::snapshot(at, &row.state, &turns, epoch.is_none(), items), at))
    }

    /// The journal after `seq` as events; journal payloads are sealed, so they carry metadata only.
    async fn durable_since(&self, session: &str, seq: u64) -> Result<Option<Vec<Event>>, Error> {
        let mut cursor = i64::try_from(seq).map_err(|_| Error::new(Code::Internal, "vendor sequence out of range"))?;
        let mut out = Vec::new();
        loop {
            let events = self.store.events_since(session, cursor, EVENT_PAGE).await?;
            for event in &events {
                out.push(recorded_event(event)?);
            }
            if out.len() > CATCH_UP_MAX {
                return Ok(None);
            }
            match events.last() {
                Some(last) if events.len() == EVENT_PAGE => cursor = last.sequence,
                _ => return Ok(Some(out)),
            }
        }
    }

    /// Publishes one committed journal record on the session's durable topic.
    pub(crate) async fn publish_committed(&self, session: &str, at: i64) -> Result<(), Error> {
        if at < 1 {
            return Err(Error::new(Code::InvalidArgument, "transcript event sequence must be positive"));
        }
        let records = self.store.events_since(session, at - 1, 1).await?;
        let Some(record) = records.first().filter(|record| record.sequence == at) else {
            return Err(Error::new(Code::Unavailable, "the committed transcript event is not available"));
        };
        self.hub.publish(&topic(session), recorded_event(record)?)
    }

    /// The event of a committed item. With a view it is sent only while the unlock that read it
    /// lasts and no protected value changed; after that it goes out without one.
    pub(super) fn item_event(
        &self,
        item: &StoredItem,
        at: u64,
        view: Option<(super::content::View, (Snapshot, u64))>,
    ) -> Result<Event, Error> {
        let bare = wire::item_event(item, at, None)?;
        let Some((view, (epoch, masked))) = view else { return Ok(Event::new(ITEM_EVENT, bare).at(at)) };
        let full = wire::item_event(item, at, Some(view))?;
        Ok(Event::new(ITEM_EVENT, full).at(at).guarded(self.sendable(epoch, masked), Some(bare.into())))
    }
}

fn recorded_event(record: &RecordedEvent) -> Result<Event, Error> {
    let at = sequence(record.sequence)?;
    let meta = &record.metadata;
    if meta.item_id.is_empty() {
        return Ok(Event::new(STATE_EVENT, wire::state_event(record)).at(at));
    }
    let revision = sequence(meta.item_revision)?;
    Ok(Event::new(ITEM_EVENT, wire::journal_item(record, at, revision)).at(at))
}
