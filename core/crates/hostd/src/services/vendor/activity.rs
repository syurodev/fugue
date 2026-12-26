//! The live activity of a running vendor turn. It lives in memory only: nothing here touches the
//! store or a log. Changes reach the topic at most four times a second per session, and the last
//! one is always sent. The port of `vendor_activity.go`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use fugue_vendor_contract::Activity;
use tokio::time::Instant;

use super::topic::{ActivityPayload, SessionsTopic};

/// The shortest gap between two published changes of one session.
const INTERVAL: Duration = Duration::from_millis(250);

#[derive(Default)]
struct Entry {
    current: Activity,
    last_sent: Option<Instant>,
    /// Set while a trailing send is scheduled; it carries whatever is current when it fires.
    waiting: bool,
}

#[derive(Default)]
pub(super) struct Activities {
    topic: OnceLock<Arc<SessionsTopic>>,
    entries: Mutex<HashMap<String, Entry>>,
    /// The line the composer shows after a model change put the effort back to the default.
    notes: Mutex<HashMap<String, String>>,
    /// Held from the choice of what to publish until it is published, so that an older activity
    /// cannot arrive after a newer one. Taken before `entries`, never by [`Activities::get`],
    /// which the publisher may call.
    publishing: Mutex<()>,
}

impl Activities {
    fn entries(&self) -> MutexGuard<'_, HashMap<String, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn bind(&self, topic: Arc<SessionsTopic>) {
        let _ = self.topic.set(topic);
    }

    pub(super) fn get(&self, session: &str) -> Activity {
        self.entries().get(session).map(|entry| entry.current.clone()).unwrap_or_default()
    }

    pub(super) fn effort_note(&self, session: &str) -> String {
        self.notes().get(session).cloned().unwrap_or_default()
    }

    /// An empty note drops the session's.
    pub(super) fn set_effort_note(&self, session: &str, note: String) {
        match note.is_empty() {
            true => self.notes().remove(session),
            false => self.notes().insert(session.to_owned(), note),
        };
    }

    fn notes(&self) -> MutexGuard<'_, HashMap<String, String>> {
        self.notes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records the new activity and publishes it, now or after the throttle gap.
    pub(super) fn set(self: &Arc<Self>, session: &str, activity: Activity) {
        let _order = self.publishing.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let mut entries = self.entries();
            if activity == Activity::default() && !entries.contains_key(session) {
                return;
            }
            let entry = entries.entry(session.to_owned()).or_default();
            if entry.current == activity {
                return;
            }
            entry.current = activity.clone();
            if entry.waiting {
                return;
            }
            let now = Instant::now();
            if let Some(at) = entry.last_sent.map(|sent| sent + INTERVAL).filter(|at| *at > now) {
                entry.waiting = true;
                let (board, session) = (Arc::clone(self), session.to_owned());
                tokio::spawn(async move {
                    tokio::time::sleep_until(at).await;
                    board.send_later(&session);
                });
                return;
            }
            entry.last_sent = Some(now);
        }
        self.publish(session, &activity);
    }

    /// Clears a session whose actor ended.
    pub(super) fn forget(self: &Arc<Self>, session: &str) {
        self.set(session, Activity::default());
        self.notes().remove(session);
        let mut entries = self.entries();
        if entries.get(session).is_some_and(|entry| !entry.waiting) {
            entries.remove(session);
        }
    }

    fn send_later(&self, session: &str) {
        let _order = self.publishing.lock().unwrap_or_else(PoisonError::into_inner);
        let latest = {
            let mut entries = self.entries();
            let Some(entry) = entries.get_mut(session) else { return };
            (entry.waiting, entry.last_sent) = (false, Some(Instant::now()));
            let latest = entry.current.clone();
            if latest == Activity::default() {
                entries.remove(session);
            }
            latest
        };
        self.publish(session, &latest);
    }

    fn publish(&self, session: &str, activity: &Activity) {
        let Some(topic) = self.topic.get() else { return };
        let payload = ActivityPayload {
            session_id: session,
            activity: &activity.name,
            thinking_tokens: activity.thinking_tokens,
            subagent_parent_item_id: &activity.subagent_parent_item_id,
            subagent_events: activity.subagent_events,
            background_agents: activity.background_agents,
        };
        topic.publish_activity(&payload, *activity == Activity::default());
    }
}
