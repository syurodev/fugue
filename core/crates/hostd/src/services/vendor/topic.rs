//! The durable `vendor-sessions` topic: a snapshot of every session, then the change journal as
//! events, and the live activity of a running turn beside it. The port of `vendor_topic.go`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use fugue_platform::errcode::{Code, Error};
use fugue_vendorstore::{refusal_of, ChangeKind, Refusal, SessionChange};
use futures::future::BoxFuture;
use futures::FutureExt;
use serde::Serialize;

use super::super::transcript::Transcripts;
use super::view::go_json;
use super::VendorSessions;
use crate::config::LogLevel;
use crate::events::{DurableTopic, Event, EventHub};
use crate::log::HostLogger;

pub(super) const TOPIC: &str = "vendor-sessions";
const CREATED: &str = "vendor_session.created";
const STATE_CHANGED: &str = "vendor_session.state_changed";
const ACTIVITY: &str = "vendor_session.activity";
const RESUME_CHANGED: &str = "vendor_session.resume_changed";
/// Not journaled: a client reads the tree again on any event of the topic, and an open card its
/// pull requests.
const PULLS_CHANGED: &str = "vendor_session.pulls_changed";
/// What the sidebar's tree of a workspace says moved with no session changing.
const TREE_CHANGED: &str = "vendor_session.tree_changed";
const CHANGE_PAGE: usize = 1000;

/// One journaled change: identity and state only.
#[derive(Serialize)]
struct Change<'a> {
    session_id: &'a str,
    state: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    waiting_reason: &'a str,
    commands_revision: i64,
    #[serde(skip_serializing_if = "str::is_empty")]
    permission_mode: &'a str,
    effort: &'a str,
}

/// What the host alone knows of whether a session can be resumed.
#[derive(Serialize)]
pub(super) struct ResumePayload<'a> {
    pub(super) session_id: &'a str,
    pub(super) resumable: bool,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub(super) resume_block: &'a str,
}

#[derive(Serialize)]
struct TreePayload<'a> {
    workspace_id: &'a str,
}

#[derive(Serialize)]
struct PullsPayload<'a> {
    session_id: &'a str,
}

/// The live activity of one session.
#[derive(Serialize)]
pub(super) struct ActivityPayload<'a> {
    pub(super) session_id: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub(super) activity: &'a str,
    #[serde(rename = "activity_thinking_tokens", skip_serializing_if = "is_zero_i64")]
    pub(super) thinking_tokens: i64,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub(super) subagent_parent_item_id: &'a str,
    #[serde(skip_serializing_if = "is_zero")]
    pub(super) subagent_events: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub(super) background_agents: u64,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

fn is_zero_i64(value: &i64) -> bool {
    *value == 0
}

pub(super) struct SessionsTopic {
    hub: Arc<EventHub>,
    /// Holds the store whose journal the topic reads.
    transcripts: Arc<Transcripts>,
    logger: Arc<HostLogger>,
    /// Reads the live state a snapshot adds to the stored rows.
    sessions: Weak<VendorSessions>,
    /// The last change published; the lock orders the publishers.
    published: tokio::sync::Mutex<i64>,
    /// The same number for the live events, which must not wait for the lock.
    cursor: AtomicU64,
}

fn sequence(value: i64) -> Result<u64, Error> {
    u64::try_from(value).map_err(|_| Error::new(Code::Internal, "negative vendor session sequence"))
}

fn change_event(change: &SessionChange) -> Result<Event, Error> {
    let kind = if change.kind == ChangeKind::Created { CREATED } else { STATE_CHANGED };
    let payload = go_json(&Change {
        session_id: &change.session_id,
        state: &change.state,
        waiting_reason: &change.waiting_reason,
        commands_revision: change.sequence,
        permission_mode: &change.permission_mode,
        effort: &change.effort,
    });
    Ok(Event::new(kind, payload).at(sequence(change.sequence)?))
}

#[derive(Serialize)]
struct Snapshot {
    sessions: Vec<super::view::View>,
}

impl SessionsTopic {
    pub(super) async fn register(
        hub: Arc<EventHub>,
        transcripts: Arc<Transcripts>,
        logger: Arc<HostLogger>,
        sessions: Weak<VendorSessions>,
    ) -> Result<Arc<Self>, Error> {
        let (_, last) = transcripts.records().session_list().await?;
        let cursor = AtomicU64::new(sequence(last)?);
        let topic = Arc::new(Self { hub, transcripts, logger, sessions, published: tokio::sync::Mutex::new(last), cursor });
        topic.hub.register_durable(TOPIC, Arc::clone(&topic) as Arc<dyn DurableTopic>)?;
        Ok(topic)
    }

    /// Publishes every committed change not yet published.
    pub(super) async fn notify(&self) {
        let mut published = self.published.lock().await;
        loop {
            let changes = match self.transcripts.records().session_changes_since(*published, CHANGE_PAGE).await {
                Ok(changes) => changes,
                Err(err) if refusal_of(&err) == Some(Refusal::ChangeCursorTooOld) => {
                    // The missing rows are gone: the subscribers start over from a snapshot.
                    if let Ok((_, last)) = self.transcripts.records().session_list().await {
                        *published = last;
                    }
                    self.hub.resync(TOPIC);
                    break;
                }
                Err(err) => {
                    self.warn("reading vendor session changes for publish failed", &err);
                    break;
                }
            };
            for change in &changes {
                let sent = change_event(change).and_then(|event| self.hub.publish(TOPIC, event));
                if let Err(err) = sent {
                    self.warn("vendor session event publish failed", &err);
                    return;
                }
                *published = change.sequence;
            }
            if changes.len() < CHANGE_PAGE {
                break;
            }
        }
        if let Ok(at) = sequence(*published) {
            self.cursor.store(at, Ordering::Release);
        }
    }

    fn warn(&self, message: &str, err: &Error) {
        self.logger.log(LogLevel::Warn, &format!("{message} error_code={}", err.code()));
    }

    /// Live state, never journaled: it keeps the last published sequence.
    pub(super) fn publish_activity(&self, payload: &ActivityPayload<'_>, empty: bool) {
        let mut event = Event::new(ACTIVITY, go_json(payload)).at(self.cursor.load(Ordering::Acquire));
        // A cleared state is the final one of its key and is never dropped.
        if !empty {
            event = event.latest_for_key(payload.session_id);
        }
        self.hub.publish_live(TOPIC, event);
    }

    /// Live state too. It has no key: one that does not fit a queue makes the subscriber read
    /// the list again.
    pub(super) fn publish_resume(&self, payload: &ResumePayload<'_>) {
        let event = Event::new(RESUME_CHANGED, go_json(payload)).at(self.cursor.load(Ordering::Acquire));
        self.hub.publish_live(TOPIC, event);
    }

    pub(super) fn publish_tree(&self, workspace: &str) {
        let event = Event::new(TREE_CHANGED, go_json(&TreePayload { workspace_id: workspace })).at(self.cursor.load(Ordering::Acquire));
        self.hub.publish_live(TOPIC, event);
    }

    pub(super) fn publish_pulls(&self, session: &str) {
        let event = Event::new(PULLS_CHANGED, go_json(&PullsPayload { session_id: session })).at(self.cursor.load(Ordering::Acquire));
        self.hub.publish_live(TOPIC, event);
    }
}

impl DurableTopic for SessionsTopic {
    fn snapshot(&self) -> BoxFuture<'_, Result<(Vec<u8>, u64), Error>> {
        async move {
            let service = self.sessions.upgrade().ok_or_else(|| Error::new(Code::Unavailable, "the host is shutting down"))?;
            // Read together: the list reflects exactly the returned sequence.
            let (records, last) = self.transcripts.records().session_list().await?;
            let sessions = service.listed_all(records).await;
            Ok((go_json(&Snapshot { sessions }), sequence(last)?))
        }
        .boxed()
    }

    /// The journal is pruned: a cursor older than its oldest row is a gap, answered with a
    /// snapshot instead.
    fn since(&self, seq: u64) -> BoxFuture<'_, Result<Option<Vec<Event>>, Error>> {
        async move {
            let mut cursor = i64::try_from(seq).map_err(|_| Error::new(Code::Internal, "vendor session sequence out of range"))?;
            let mut out = Vec::new();
            loop {
                let changes = match self.transcripts.records().session_changes_since(cursor, CHANGE_PAGE).await {
                    Ok(changes) => changes,
                    Err(err) if refusal_of(&err) == Some(Refusal::ChangeCursorTooOld) => return Ok(None),
                    Err(err) => return Err(err),
                };
                for change in &changes {
                    out.push(change_event(change)?);
                }
                match changes.last() {
                    Some(last) if changes.len() == CHANGE_PAGE => cursor = last.sequence,
                    _ => return Ok(Some(out)),
                }
            }
        }
        .boxed()
    }
}
