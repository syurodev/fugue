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

/// The longest incarnation id a cursor keeps. The host's are UUIDs; a longer one is not a cursor to send back.
const MAX_INCARNATION_BYTES: usize = 256;

/// What a message means for the topic's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observed {
    /// A snapshot or an event: show it. A topic that delivers one is alive, so its backoff may start over.
    Deliver,
    /// The host says the client fell too far behind: its state is stale, read the topic again from a snapshot.
    Resync,
    /// Anything else (a plain end, an empty message): nothing to show, and no sign the topic is healthy.
    Other,
}

/// The pause before a topic is subscribed again. It doubles on each attempt without a delivered message,
/// up to the cap, and starts over after one. Each topic task owns its own; it does not outlive the task.
#[derive(Debug)]
pub struct Backoff(Duration);

impl Default for Backoff {
    fn default() -> Self {
        Self(RESUBSCRIBE_DELAY)
    }
}

impl Backoff {
    /// How long to wait now; the next wait is twice as long.
    pub fn next_delay(&mut self) -> Duration {
        let now = self.0;
        self.0 = (now * 2).min(RESUBSCRIBE_DELAY_MAX);
        now
    }

    pub fn reset(&mut self) {
        self.0 = RESUBSCRIBE_DELAY;
    }
}

/// The cursors of every topic the app follows. Clones share the state. A topic has an entry only while it
/// holds a cursor, and `forget` removes it, so the map is as large as the topics in use.
#[derive(Clone, Default)]
pub struct Router {
    cursors: Arc<Mutex<HashMap<String, Cursor>>>,
}

impl Router {
    fn with<T>(&self, f: impl FnOnce(&mut HashMap<String, Cursor>) -> T) -> T {
        // A panic while the lock was held cannot leave a half-updated cursor: every update is one assignment.
        f(&mut self.cursors.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Where to resume the topic, `None` to start from its snapshot.
    pub fn cursor(&self, topic: &str) -> Option<Cursor> {
        self.with(|m| m.get(topic).cloned())
    }

    /// Records a message from the topic: the cursor moves.
    pub fn observe(&self, topic: &str, message: &SubscribeResponse) -> Observed {
        self.with(|cursors| match &message.kind {
            Some(Kind::Snapshot(snapshot)) => {
                if snapshot.incarnation_id.len() > MAX_INCARNATION_BYTES {
                    // Not something to send back: the next subscribe starts from a snapshot.
                    cursors.remove(topic);
                } else {
                    cursors
                        .insert(topic.to_owned(), Cursor { incarnation_id: snapshot.incarnation_id.clone(), sequence: snapshot.sequence });
                }
                Observed::Deliver
            }
            Some(Kind::Event(event)) => {
                // Events of one stream rise; a repeated or lower sequence never moves the cursor back.
                match cursors.get_mut(topic) {
                    Some(cursor) if event.sequence > cursor.sequence => cursor.sequence = event.sequence,
                    Some(_) => {}
                    None => {
                        cursors.insert(topic.to_owned(), Cursor { incarnation_id: String::new(), sequence: event.sequence });
                    }
                }
                Observed::Deliver
            }
            Some(Kind::End(end)) if end.resync_required => {
                cursors.remove(topic);
                Observed::Resync
            }
            Some(Kind::End(_)) | None => Observed::Other,
        })
    }

    /// A live item of the topic was dropped, or its subscribe cannot carry the cursor, so the cursor is
    /// not to be trusted: the next subscribe starts from a snapshot. Other topics keep theirs.
    pub fn dropped(&self, topic: &str) {
        self.forget(topic);
    }

    /// The caller drops its state for the topic (another session was selected): the next subscribe starts
    /// from a snapshot, and the topic takes no room.
    pub fn forget(&self, topic: &str) {
        self.with(|m| m.remove(topic));
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.with(|m| m.len())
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
        assert_eq!(router.observe("quota", &end(false)), Observed::Other);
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
    fn the_backoff_doubles_to_the_cap_and_starts_over_after_a_reset() {
        let mut backoff = Backoff::default();
        let waits: Vec<_> = (0..9).map(|_| backoff.next_delay()).collect();
        let ms = Duration::from_millis;
        assert_eq!(waits[..7], [ms(500), ms(1000), ms(2000), ms(4000), ms(8000), ms(16000), ms(30000)]);
        assert_eq!(waits[8], ms(30000));
        backoff.reset();
        assert_eq!(backoff.next_delay(), RESUBSCRIBE_DELAY);
        // Another topic's backoff is its own.
        assert_eq!(Backoff::default().next_delay(), RESUBSCRIBE_DELAY);
    }

    #[test]
    fn an_end_that_is_not_a_resync_and_an_empty_message_are_not_delivered_items() {
        let router = Router::default();
        assert_eq!(router.observe("t", &end(false)), Observed::Other);
        assert_eq!(router.observe("t", &SubscribeResponse { kind: None }), Observed::Other);
        assert_eq!(router.observe("t", &snapshot("i", 1)), Observed::Deliver);
        assert_eq!(router.observe("t", &event(2)), Observed::Deliver);
    }

    #[test]
    fn an_oversize_incarnation_id_is_not_kept() {
        let router = Router::default();
        router.observe("t", &snapshot("i", 1));
        router.observe("t", &snapshot(&"x".repeat(MAX_INCARNATION_BYTES + 1), 2));
        assert_eq!(router.cursor("t"), None);
        router.observe("t", &snapshot(&"x".repeat(MAX_INCARNATION_BYTES), 3));
        assert_eq!(router.cursor("t").map(|c| c.sequence), Some(3));
    }

    #[test]
    fn the_map_holds_only_topics_with_a_cursor_and_shrinks_on_forget() {
        let router = Router::default();
        assert_eq!(router.cursor("a"), None);
        assert_eq!(router.len(), 0);
        router.observe("a", &snapshot("i", 1));
        router.observe("b", &snapshot("i", 1));
        assert_eq!(router.len(), 2);
        router.forget("a");
        router.dropped("b");
        assert_eq!(router.len(), 0);
        router.forget("never-seen");
        assert_eq!(router.len(), 0);
    }
}
