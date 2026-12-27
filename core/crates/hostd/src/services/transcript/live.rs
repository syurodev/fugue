//! What is streaming: the latest view of each item that is not durable yet, held in memory, and
//! the write path that records items and publishes them. The port of the live half of
//! `internal/app/transcript.go`, `transcript_topics.go` and `transcript_write.go`.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::SystemTime;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_transcript::{
    fit_storage, Content, Delta, DeltaCoalescer, DeltaSink, Item, Kind, Metadata, View as Shown, ViewKind, MESSAGE_CUT_OFF,
};
use fugue_vault::sealing::MAX_PAYLOAD_PLAINTEXT_BYTES;
use fugue_vendorstore::{Event as StoreEvent, Item as StoreItem, ItemMetadata};

use super::content::{self, View};
use super::encode::encode;
use super::mask::Noted;
use super::{topics, wire, Transcripts};
use crate::events::Event;

/// How many completed pins a session keeps after a prune; it never holds more than twice that.
const PINS: usize = 1024;
const MAX_FIT_ROUNDS: usize = 64;

#[derive(Clone)]
pub(super) struct LiveView {
    pub(super) view: Shown,
    pub(super) revision: u64,
    pub(super) kind: Kind,
    pub(super) arrival: u64,
    pub(super) arrived_at: SystemTime,
    /// The generation of the protected values it was masked under.
    masked: u64,
}

#[derive(Default)]
struct Held {
    views: HashMap<String, LiveView>,
    /// The revision each finished item was pinned at: a view whose base is below it is stale.
    completed: HashMap<String, u64>,
    pinned: VecDeque<String>,
    arrivals: u64,
    publisher: Option<Arc<DeltaCoalescer>>,
}

/// One registered session.
#[derive(Default)]
pub(super) struct SessionLive {
    held: Mutex<Held>,
    /// The ids of the messages the vendor has not taken yet.
    pub(super) waiting: Mutex<Vec<String>>,
}

impl SessionLive {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Forgets every view and stops the publisher.
    pub(super) fn drop_content(&self) {
        let held = std::mem::take(&mut *self.held());
        // Dropping the publisher stops it and discards what it had pending.
        drop(held);
    }

    /// The views masked with the protected values of `generation`.
    pub(super) fn views(&self, generation: u64) -> HashMap<String, LiveView> {
        let held = self.held();
        held.views
            .iter()
            // A completed item's durable state supersedes an older view.
            .filter(|(id, live)| live.masked == generation && live.revision >= held.completed.get(*id).copied().unwrap_or(0))
            .map(|(id, live)| (id.clone(), live.clone()))
            .collect()
    }

    fn pin(&self, item: &str, revision: u64) {
        let mut held = self.held();
        if held.completed.insert(item.to_owned(), revision).is_some() {
            held.pinned.retain(|pinned| pinned != item);
        }
        held.pinned.push_back(item.to_owned());
        if held.pinned.len() > 2 * PINS {
            let over = held.pinned.len() - PINS;
            let old: Vec<String> = held.pinned.drain(..over).collect();
            for id in old {
                held.completed.remove(&id);
            }
        }
    }

    pub(super) fn publisher(&self) -> Option<Arc<DeltaCoalescer>> {
        self.held().publisher.clone()
    }

    fn forget(&self, item: &str) {
        self.held().views.remove(item);
    }
}

/// Takes what one session's publisher produces.
struct Sink {
    service: Weak<Transcripts>,
    live: Weak<SessionLive>,
    session: String,
    /// The lock count the publisher started under.
    locks: u64,
    noted: Arc<Noted>,
}

impl DeltaSink for Sink {
    fn publish(&self, delta: Delta) {
        if let (Some(service), Some(live)) = (self.service.upgrade(), self.live.upgrade()) {
            service.publish_delta(&self.session, &live, (self.locks, self.noted.take()), delta);
        }
    }
}

impl Transcripts {
    fn publish_delta(&self, session: &str, live: &SessionLive, (locks, masked): (u64, u64), delta: Delta) {
        let Some(epoch) = self.epoch() else { return };
        {
            let mut held = live.held();
            // The guard sets the flag and counts the lock before it empties the session, so a view
            // cannot land after, even one masked across a lock and an unlock.
            if self.locked.load(Ordering::Acquire)
                || self.locks.load(Ordering::Acquire) != locks
                || delta.base_revision < held.completed.get(&delta.item_id).copied().unwrap_or(0)
            {
                return;
            }
            let next = held.arrivals + 1;
            let now = self.clock.now();
            let (arrival, arrived_at) = held.views.get(&delta.item_id).map_or((next, now), |old| (old.arrival, old.arrived_at));
            held.arrivals = held.arrivals.max(arrival);
            let view = delta.view.clone();
            let entry = LiveView { view, revision: delta.base_revision, kind: delta.kind, arrival, arrived_at, masked };
            held.views.insert(delta.item_id.clone(), entry);
        }
        let payload = wire::delta(&delta.item_id, delta.base_revision, delta.kind, View::from(delta.view));
        let event = Event::new(topics::DELTA_EVENT, payload).latest_for_key(&delta.item_id).guarded(self.sendable(epoch, masked), None);
        if self.hub.publish(&topics::delta_topic(session), event).is_err() {
            self.logger.log(crate::config::LogLevel::Warn, "the transcript delta publish failed");
        }
    }

    /// The delta topic's snapshot, from memory alone.
    pub(super) fn delta_snapshot(&self, live: &SessionLive) -> Vec<u8> {
        let Some(epoch) = self.epoch() else { return wire::delta_snapshot(true, Vec::new()) };
        let generation = self.mask.generation();
        let mut views: Vec<(String, LiveView)> = live.views(generation).into_iter().collect();
        views.sort_by_key(|(_, live)| live.arrival);
        let items = views.into_iter().map(|(id, live)| wire::delta_of(&id, live.revision, live.kind, View::from(live.view))).collect();
        if !self.still(&epoch) {
            wire::delta_snapshot(true, Vec::new())
        } else if self.mask.generation() != generation {
            wire::delta_snapshot(false, Vec::new())
        } else {
            wire::delta_snapshot(false, items)
        }
    }

    pub(super) fn live_of(&self, session: &str) -> Option<Arc<SessionLive>> {
        self.sessions().get(session).cloned()
    }

    /// Takes one streaming update of an item. Updates for an unknown session, and every update
    /// while the vault is locked, are dropped.
    pub(crate) fn stream_item(self: &Arc<Self>, session: &str, item: &str, base: u64, kind: ViewKind, item_kind: Kind, content: &str) {
        let Some(live) = self.live_of(session).filter(|_| self.epoch().is_some()) else { return };
        let publisher = {
            let mut held = live.held();
            if self.locked.load(Ordering::Acquire) {
                return;
            }
            if held.publisher.is_none() {
                let locks = self.locks.load(Ordering::Acquire);
                let (noted, service) = (Arc::new(Noted::new(Arc::clone(&self.mask))), Arc::downgrade(self));
                let sink = Sink { service, live: Arc::downgrade(&live), session: session.to_owned(), locks, noted: Arc::clone(&noted) };
                match DeltaCoalescer::new(&self.supervisor, Arc::new(sink), noted) {
                    Ok(publisher) => held.publisher = Some(Arc::new(publisher)),
                    Err(_) => self.logger.log(crate::config::LogLevel::Warn, "a transcript publisher did not start"),
                }
            }
            held.publisher.clone()
        };
        if let Some(publisher) = publisher {
            publisher.grow(item, base, kind, item_kind, content);
        }
    }

    /// Stores a new item with its content and raw vendor event, and publishes it once committed.
    pub(crate) async fn record_item(&self, session: &str, expected: i64, item: &Item, raw: &[u8]) -> Result<(), Error> {
        item.validate()?;
        self.store_item(session, expected, item, raw, "TranscriptItemRecorded", 0, 1).await
    }

    /// Stores a later revision of an item.
    pub(crate) async fn update_item(&self, session: &str, expected: i64, old: &Item, next: &Item, raw: &[u8]) -> Result<(), Error> {
        fugue_transcript::validate_update(old, next)?;
        let replaced = i64::try_from(next.revision).map_err(|_| Error::new(Code::Internal, "transcript revision out of range"))?;
        self.store_item(session, expected, next, raw, "TranscriptItemUpdated", replaced, next.revision + 1).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn store_item(
        &self,
        session: &str,
        expected: i64,
        item: &Item,
        raw: &[u8],
        event: &str,
        replaced: i64,
        revision: u64,
    ) -> Result<(), Error> {
        let fitted = fit(item.content.clone(), MAX_PAYLOAD_PLAINTEXT_BYTES)?;
        let raw = fit_storage(raw, MAX_PAYLOAD_PLAINTEXT_BYTES as i64);
        let mut metadata = item.metadata.as_ref().map(stored_metadata).unwrap_or_default();
        if item.turn_id.starts_with("vendor-") {
            metadata.origin = "vendor".to_owned();
        }
        metadata.content_truncated = fitted.original > 0;
        metadata.original_content_bytes = i64::try_from(fitted.original).unwrap_or(i64::MAX);
        metadata.raw_truncated = raw.1;
        metadata.original_raw_bytes = if raw.1 { i64::try_from(raw.2).unwrap_or(i64::MAX) } else { 0 };
        let stored = StoreItem {
            metadata,
            id: item.id.clone(),
            turn_id: item.turn_id.clone(),
            kind: item.kind.as_str().to_owned(),
            revision: replaced,
            content: fitted.data.map(Secret::new),
            raw: (!raw.0.is_empty()).then(|| Secret::new(raw.0)),
        };
        // The pin and the completion come before the append: the durable event that follows carries
        // the final state, so no older view may follow it.
        let live = self.live_of(session);
        if let Some(live) = &live {
            live.pin(&item.id, revision);
            if let Some(publisher) = live.publisher() {
                publisher.complete(&item.id, revision);
            }
        }
        let mut append = StoreEvent::new(event);
        append.item = Some(stored);
        let committed = self.store.append(session, expected, append).await;
        let result = match committed {
            Ok(at) => {
                if let Some(observer) = self.observer.get().and_then(Weak::upgrade) {
                    observer.committed(session, item);
                }
                self.publish_item(session, at, &item.id, fitted.content).await
            }
            Err(err) => Err(self.after_refused_append(session, expected, &item.turn_id, err).await),
        };
        if let Some(live) = &live {
            live.forget(&item.id);
        }
        result
    }

    async fn publish_item(&self, session: &str, at: i64, id: &str, content: Option<Content>) -> Result<(), Error> {
        let committed = self.store.stored_item(session, id).await?;
        let at = u64::try_from(at).map_err(|_| Error::new(Code::Internal, "negative vendor sequence"))?;
        // The journal is committed: without the protected values the event goes out without a view.
        let epoch = self.read_epoch().await.unwrap_or_default();
        let masked = self.mask.generation();
        let view = epoch
            .zip(content)
            .map(|(epoch, content)| (content::item_view(content, Kind::parse(&committed.kind), self.mask.as_ref()), (epoch, masked)));
        let event = self.item_event(&committed, at, view.filter(|(view, _)| !view.is_empty()))?;
        // The journal is committed: a failed publish is the topic owner's fault, not the caller's.
        if self.hub.publish(&topics::topic(session), event).is_err() {
            self.logger.log(crate::config::LogLevel::Warn, "the transcript event publish failed");
        }
        Ok(())
    }

    /// The session's payload total is the one refusal that ends the turn.
    async fn after_refused_append(&self, session: &str, expected: i64, turn: &str, err: Error) -> Error {
        if fugue_vendorstore::refusal_of(&err) != Some(fugue_vendorstore::Refusal::PayloadLimit) {
            return err;
        }
        let mut ended = StoreEvent::new("VendorTurnEnded");
        ended.turn_id = turn.to_owned();
        ended.outcome = "failed".to_owned();
        ended.failure_code = "storage".to_owned();
        let limit = || Error::new(Code::FailedPrecondition, "the session payload limit is reached");
        match self.store.append(session, expected, ended).await {
            Ok(_) => limit(),
            Err(ending) => Error::wrap(Code::FailedPrecondition, "the session payload limit is reached", ending),
        }
    }
}

struct Fitted {
    data: Option<Vec<u8>>,
    content: Option<Content>,
    /// The size of the largest field before it was cut; zero when nothing was.
    original: usize,
}

/// Fits the largest field to `limit` before the content is encoded, never the encoded bytes.
fn fit(content: Option<Content>, limit: usize) -> Result<Fitted, Error> {
    let nothing = Fitted { data: None, content: None, original: 0 };
    let Some(mut content) = content else { return Ok(nothing) };
    let original = content::large_fields(&mut content).iter().map(|field| field.len()).max().unwrap_or(0);
    let mut truncated = false;
    for _ in 0..MAX_FIT_ROUNDS {
        let data = encode(&content);
        // A content that encodes to an empty object carries nothing protected.
        if data == "{}" {
            return Ok(nothing);
        }
        if data.len() <= limit {
            let original = if truncated { original } else { 0 };
            return Ok(Fitted { data: Some(data.into_bytes()), content: Some(content), original });
        }
        let fields = content::large_fields(&mut content);
        let Some(field) = content::largest(fields) else { break };
        if field.len() <= 1 {
            break;
        }
        let shrink = (field.len() * limit / data.len()).min(field.len() - 1);
        *field = String::from_utf8_lossy(&fit_storage(field.as_bytes(), shrink as i64).0).into_owned();
        truncated = true;
    }
    Err(Error::new(Code::InvalidArgument, "transcript content cannot fit the payload limit"))
}

fn millis(nanos: i64) -> i64 {
    nanos / 1_000_000
}

fn cut_off(cut: bool) -> String {
    if cut {
        MESSAGE_CUT_OFF.to_owned()
    } else {
        String::new()
    }
}

/// The allowlisted part of an item's metadata (INV-09).
fn stored_metadata(metadata: &Metadata) -> ItemMetadata {
    let mut m = ItemMetadata::default();
    match metadata {
        Metadata::UserMessage(v) => (m.origin, m.status) = (v.origin.clone(), v.status.clone()),
        Metadata::AssistantMessage(v) => (m.model, m.task_id, m.status) = (v.model_id.clone(), v.task_id.clone(), cut_off(v.cut_off)),
        Metadata::Reasoning(v) => {
            (m.reasoning_state, m.task_id, m.status) = (v.status.clone(), v.task_id.clone(), cut_off(v.cut_off));
        }
        Metadata::ToolCall(v) => {
            (m.tool, m.status, m.exit_code, m.duration_millis) = (v.tool_name.clone(), v.status.clone(), v.exit_code, millis(v.duration));
            (m.worker_id, m.task_id, m.resumes) = (v.worker_id.clone(), v.task_id.clone(), v.resumes.clone());
        }
        Metadata::FileChange(v) => {
            (m.change_kind, m.lines_added, m.lines_removed, m.task_id) = (v.change.clone(), v.added, v.removed, v.task_id.clone());
        }
        Metadata::Approval(v) => {
            (m.request_kind, m.decision) = (v.request_type.clone(), v.decision.clone());
            (m.decider, m.receipt) = (v.decider.clone(), v.receipt.clone());
        }
        Metadata::Plan(v) => (m.step_count, m.current_step) = (v.steps, v.current),
        Metadata::Subagent(v) => {
            (m.status, m.task_id, m.tool, m.step_count) = (v.status.clone(), v.task_id.clone(), v.tool_name.clone(), v.steps);
            (m.duration_millis, m.background, m.model) = (millis(v.duration), v.background, v.model_id.clone());
        }
        Metadata::Command(v) => m.source = v.source.clone(),
        Metadata::TeamProposal(v) => (m.proposal_id, m.agent_count, m.decision) = (v.proposal_id.clone(), v.agents, v.decision.clone()),
        Metadata::TaskLink(v) => (m.task_id, m.agent, m.status) = (v.task_id.clone(), v.agent_id.clone(), v.status.clone()),
        Metadata::Usage(v) => {
            (m.input_tokens, m.output_tokens, m.cache_tokens, m.cost) = (v.input_tokens, v.output_tokens, v.cache_tokens, v.cost);
        }
        Metadata::Quota(v) => {
            (m.account, m.window, m.used) = (v.account_id.clone(), v.window.clone(), v.used);
            m.reset_at = fugue_platform::clock::rfc3339_utc(v.resets_at.unwrap_or(SystemTime::UNIX_EPOCH));
        }
        Metadata::Notice(v) => {
            (m.level, m.code, m.finding_count) = (v.level.clone(), v.code.clone(), v.findings);
            (m.finding_files, m.scan_incomplete) = (v.files, v.scan_incomplete);
        }
        Metadata::TurnDiff(v) => {
            (m.status, m.files_added, m.files_modified) = (v.status.clone(), v.files_added, v.files_modified);
            (m.files_deleted, m.files_renamed, m.overlapped) = (v.files_deleted, v.files_renamed, v.overlapped);
            (m.lines_added, m.lines_removed) = (v.lines_added, v.lines_removed);
        }
    }
    m
}
