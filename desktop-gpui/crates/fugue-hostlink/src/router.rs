//! The topic router's state: one cursor and one backoff per topic, kept across connections so a topic
//! resumes where it stopped after a reconnect. It holds no tasks and does no I/O (`subscriptions.rs`
//! runs the streams), so the resume and resync rules are tested without a host.
//!
//! A cursor is the topic's incarnation and the last sequence seen; the host answers a cursor it cannot
//! continue from (another incarnation, a gap too old) with a fresh snapshot, so a stale cursor costs a
//! snapshot, never a wrong state.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::pb::host::subscribe_response::Kind;
use super::pb::host::SubscribeResponse;

/// Pause before a topic is subscribed again after its stream ended; the host answers with a snapshot or the
/// events since the cursor. It doubles on each attempt that got no message, up to the cap, and starts over
/// after a message.
pub const RESUBSCRIBE_DELAY: Duration = Duration::from_millis(500);
pub const RESUBSCRIBE_DELAY_MAX: Duration = Duration::from_secs(30);

/// A position in one topic's event sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub incarnation_id: String,
    pub sequence: u64,
}

/// What a message means for the topic's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observed {
    /// Show it.
    Deliver,
    /// The host says the client fell too far behind: its state is stale, read the topic again from a snapshot.
    Resync,
}

struct TopicState {
    cursor: Option<Cursor>,
    delay: Duration,
}

impl Default for TopicState {
    fn default() -> Self {
        Self { cursor: None, delay: RESUBSCRIBE_DELAY }
    }
}

/// The cursors and backoffs of every topic the app follows. Clones share the state.
#[derive(Clone, Default)]
pub struct Router {
    topics: Arc<Mutex<HashMap<String, TopicState>>>,
}

impl Router {
    fn with<T>(&self, topic: &str, f: impl FnOnce(&mut TopicState) -> T) -> T {
        // A panic while the lock was held cannot leave a half-updated cursor: every update is one assignment.
        let mut topics = self.topics.lock().unwrap_or_else(PoisonError::into_inner);
        f(topics.entry(topic.to_owned()).or_default())
    }

    /// Where to resume the topic, `None` to start from its snapshot.
    pub fn cursor(&self, topic: &str) -> Option<Cursor> {
        self.with(topic, |t| t.cursor.clone())
    }

    /// Records a message from the topic: the cursor moves, the backoff starts over.
    pub fn observe(&self, topic: &str, message: &SubscribeResponse) -> Observed {
        self.with(topic, |state| {
            state.delay = RESUBSCRIBE_DELAY;
            match &message.kind {
                Some(Kind::Snapshot(snapshot)) => {
                    state.cursor = Some(Cursor { incarnation_id: snapshot.incarnation_id.clone(), sequence: snapshot.sequence });
                    Observed::Deliver
                }
                Some(Kind::Event(event)) => {
                    let incarnation_id = state.cursor.as_ref().map(|c| c.incarnation_id.clone()).unwrap_or_default();
                    // Events of one stream rise; a repeated or lower sequence never moves the cursor back.
                    if state.cursor.as_ref().is_none_or(|c| event.sequence > c.sequence) {
                        state.cursor = Some(Cursor { incarnation_id, sequence: event.sequence });
                    }
                    Observed::Deliver
                }
                Some(Kind::End(end)) if end.resync_required => {
                    state.cursor = None;
                    Observed::Resync
                }
                Some(Kind::End(_)) | None => Observed::Deliver,
            }
        })
    }

    /// A live item of the topic was dropped, so its cursor is past something the UI never got: the next
    /// subscribe starts from a snapshot. Other topics keep theirs.
    pub fn dropped(&self, topic: &str) {
        self.with(topic, |t| t.cursor = None);
    }

    /// The caller drops its state for the topic (another session was selected): the next subscribe starts
    /// from a snapshot, with a fresh backoff.
    pub fn forget(&self, topic: &str) {
        self.with(topic, |t| *t = TopicState::default());
    }

    /// How long to wait before subscribing again. Each call without a message in between doubles it.
    pub fn next_delay(&self, topic: &str) -> Duration {
        self.with(topic, |t| {
            let now = t.delay;
            t.delay = (now * 2).min(RESUBSCRIBE_DELAY_MAX);
            now
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pb::host::{HostEvent, SnapshotEvent, StreamEnd};

    fn snapshot(incarnation: &str, sequence: u64) -> SubscribeResponse {
        SubscribeResponse { kind: Some(Kind::Snapshot(SnapshotEvent { sequence, state: Vec::new(), incarnation_id: incarnation.into() })) }
    }

    fn event(sequence: u64) -> SubscribeResponse {
        SubscribeResponse { kind: Some(Kind::Event(HostEvent { sequence, r#type: "x".into(), payload: Vec::new() })) }
    }

    fn end(resync_required: bool) -> SubscribeResponse {
        SubscribeResponse { kind: Some(Kind::End(StreamEnd { resync_required })) }
    }

    #[test]
    fn a_topic_with_no_message_has_no_cursor() {
        assert_eq!(Router::default().cursor("quota"), None);
    }

    #[test]
    fn a_snapshot_sets_the_cursor_and_events_move_it_keeping_the_incarnation() {
        let router = Router::default();
        router.observe("quota", &snapshot("inc-1", 5));
        router.observe("quota", &event(6));
        router.observe("quota", &event(9));
        assert_eq!(router.cursor("quota"), Some(Cursor { incarnation_id: "inc-1".into(), sequence: 9 }));
    }

    #[test]
    fn a_lower_or_repeated_event_never_moves_the_cursor_back() {
        let router = Router::default();
        router.observe("quota", &snapshot("inc-1", 5));
        router.observe("quota", &event(4));
        router.observe("quota", &event(5));
        assert_eq!(router.cursor("quota").map(|c| c.sequence), Some(5));
    }

    #[test]
    fn a_new_snapshot_replaces_the_cursor_even_when_lower() {
        let router = Router::default();
        router.observe("quota", &snapshot("inc-1", 50));
        router.observe("quota", &snapshot("inc-2", 3));
        assert_eq!(router.cursor("quota"), Some(Cursor { incarnation_id: "inc-2".into(), sequence: 3 }));
    }

    #[test]
    fn an_end_that_requires_a_resync_clears_the_cursor_and_a_plain_end_keeps_it() {
        let router = Router::default();
        router.observe("quota", &snapshot("inc-1", 5));
        assert_eq!(router.observe("quota", &end(false)), Observed::Deliver);
        assert!(router.cursor("quota").is_some());
        assert_eq!(router.observe("quota", &end(true)), Observed::Resync);
        assert_eq!(router.cursor("quota"), None);
    }

    #[test]
    fn topics_keep_separate_cursors_and_a_drop_or_forget_touches_only_its_own() {
        let router = Router::default();
        router.observe("transcript:a", &snapshot("i", 1));
        router.observe("transcript:b", &snapshot("i", 2));
        router.observe("quota", &snapshot("i", 3));
        router.dropped("transcript:a");
        assert_eq!(router.cursor("transcript:a"), None);
        router.forget("transcript:b");
        assert_eq!(router.cursor("transcript:b"), None);
        assert_eq!(router.cursor("quota").map(|c| c.sequence), Some(3));
    }

    #[test]
    fn the_backoff_doubles_to_the_cap_and_starts_over_after_a_message() {
        let router = Router::default();
        let waits: Vec<_> = (0..9).map(|_| router.next_delay("t")).collect();
        let secs = |ms: u64| Duration::from_millis(ms);
        assert_eq!(waits[..7], [secs(500), secs(1000), secs(2000), secs(4000), secs(8000), secs(16000), secs(30000)]);
        assert_eq!(waits[8], secs(30000));
        router.observe("t", &event(1));
        assert_eq!(router.next_delay("t"), RESUBSCRIBE_DELAY);
        // Another topic's backoff is its own.
        assert_eq!(router.next_delay("u"), RESUBSCRIBE_DELAY);
    }
}
