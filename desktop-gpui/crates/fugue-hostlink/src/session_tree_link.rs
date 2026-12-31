//! The session tree side of the link thread (FUG-406): the commands the store sends, the topics followed for as
//! long as a connection lives, and the answers. Same shape as `vault_link.rs`.
//!
//! The topics send signals, never state: a message of any kind on `vendor-sessions` (an activity tick too: it is
//! what changes "N in background"), `interaction` or `workspaces` means the tree may have moved. The payload is
//! not read. The store coalesces the signals into reads; this file only forwards them.

use std::sync::atomic::{AtomicU64, Ordering};

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::pb::host::subscribe_response::Kind;
use super::pb::host::SubscribeResponse;
use super::session_tree::{TreeRequest, TreeUpdate};
use super::subscriptions::{Flow, Handler, Source, Subscriptions};
use super::topics::{TOPIC_INTERACTION, TOPIC_VENDOR_SESSIONS, TOPIC_WORKSPACES};
use super::worker::Updates;
use super::Update;

/// What the store asks of the link. Each is a read; none waits on the UI thread.
pub enum TreeCommand {
    Workspaces,
    Tree(TreeRequest),
    Search(TreeRequest),
    /// The pull requests of one session, for its card.
    Pulls {
        session_id: String,
        refresh: bool,
    },
}

/// True for a topic message that means "read the tree again": a snapshot or any event.
pub fn tree_signal(message: &SubscribeResponse) -> bool {
    matches!(message.kind, Some(Kind::Snapshot(_) | Kind::Event(_)))
}

/// True for the event that says the pull requests of a session changed. Its payload is not read.
pub fn pulls_changed(message: &SubscribeResponse) -> bool {
    matches!(&message.kind, Some(Kind::Event(event)) if event.r#type == "vendor_session.pulls_changed")
}

/// Rises with every read, across the whole process; taken before the call runs.
static CALL_SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    CALL_SEQ.fetch_add(1, Ordering::Relaxed) + 1
}

/// Follows the three topics. Each sends a snapshot first, which is a signal, so the first read needs no call of its
/// own (the store coalesces the three snapshots into at most two rounds); a dropped message only needs the signal
/// again. Only the `workspaces` topic says the workspace list may have moved.
pub fn follow_topics<S: Source>(subs: &mut Subscriptions<S>, updates: &Updates) {
    for topic in [TOPIC_VENDOR_SESSIONS, TOPIC_INTERACTION, TOPIC_WORKSPACES] {
        let (on_message, on_resync, on_reopen) = (updates.clone(), updates.clone(), updates.clone());
        let workspaces = topic == TOPIC_WORKSPACES;
        // The `interaction` topic also moves the pending approvals (FUG-416): the store forwards the flag.
        let interaction = topic == TOPIC_INTERACTION;
        let sessions = topic == TOPIC_VENDOR_SESSIONS;
        subs.add(
            topic,
            Handler::new(
                move |message| {
                    if !tree_signal(&message) {
                        return Flow::Continue;
                    }
                    match on_message.tree_signal(workspaces, interaction) {
                        Flow::Continue if sessions && pulls_changed(&message) => on_message.pulls_changed(),
                        flow => flow,
                    }
                },
                move || on_resync.send(Update::Tree(TreeUpdate::Signal { workspaces, interaction })),
            )
            // Also after a resync: the event is not journaled, so one published meanwhile does not come again.
            .with_reopen(move || {
                if sessions {
                    on_reopen.send(Update::Tree(TreeUpdate::PullsChanged));
                }
            }),
        );
    }
}

/// Runs a read on its own task and reports its answer.
pub fn dispatch(client: &HostClient, updates: &Updates, command: TreeCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    let seq = next_seq();
    tokio::spawn(async move {
        let update = match command {
            TreeCommand::Workspaces => TreeUpdate::Workspaces { seq, result: client.list_workspaces().await.map_err(RpcFailure::from) },
            TreeCommand::Tree(request) => {
                let (workspace_id, asked) = (request.workspace_id.clone(), request.asked);
                let result = client.session_tree(request).await.map(Box::new).map_err(RpcFailure::from);
                TreeUpdate::Tree { seq, workspace_id, asked, result }
            }
            TreeCommand::Search(request) => {
                let workspace_id = request.workspace_id.clone();
                let result = client.session_tree(request).await.map(Box::new).map_err(RpcFailure::from);
                TreeUpdate::Search { seq, workspace_id, result }
            }
            TreeCommand::Pulls { session_id, refresh } => {
                let result = client.session_pulls(session_id.clone(), refresh).await.map(Box::new).map_err(RpcFailure::from);
                TreeUpdate::Pulls { seq, session_id, result }
            }
        };
        updates.send(Update::Tree(update));
    });
}

/// While there is no connection a read cannot run; the store is told so it does not wait for an answer.
pub fn refuse(updates: &Updates, command: TreeCommand) {
    let failure = || RpcFailure { code: "unavailable".into() };
    let seq = next_seq();
    let update = match command {
        TreeCommand::Workspaces => TreeUpdate::Workspaces { seq, result: Err(failure()) },
        TreeCommand::Tree(request) => {
            TreeUpdate::Tree { seq, asked: request.asked, workspace_id: request.workspace_id, result: Err(failure()) }
        }
        TreeCommand::Search(request) => TreeUpdate::Search { seq, workspace_id: request.workspace_id, result: Err(failure()) },
        TreeCommand::Pulls { session_id, .. } => TreeUpdate::Pulls { seq, session_id, result: Err(failure()) },
    };
    updates.send(Update::Tree(update));
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use super::*;
    use crate::error::LinkError;
    use crate::pb::host::{HostEvent, SnapshotEvent, StreamEnd};
    use crate::router::{Cursor, Router};
    use crate::subscriptions::Events;

    #[test]
    fn each_read_takes_a_higher_number_than_the_one_before() {
        let (a, b, c) = (next_seq(), next_seq(), next_seq());
        assert!(a < b && b < c);
    }

    /// Gives the sessions' topic the streams of `scripts`, one per subscribe; every other topic stays quiet. A stream
    /// whose script ran out stays open, unless it ends with `None`.
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<VecDeque<Vec<Option<SubscribeResponse>>>>>);

    struct Scripted(VecDeque<Option<SubscribeResponse>>);

    impl Events for Scripted {
        async fn next(&mut self) -> Result<Option<SubscribeResponse>, LinkError> {
            match self.0.pop_front() {
                Some(step) => Ok(step),
                None => std::future::pending().await,
            }
        }
    }

    impl Source for Fake {
        type Events = Scripted;

        async fn open(&self, topic: &str, _: Option<&Cursor>) -> Result<Scripted, LinkError> {
            let script = match topic == TOPIC_VENDOR_SESSIONS {
                true => self.0.lock().unwrap_or_else(PoisonError::into_inner).pop_front(),
                false => None,
            };
            Ok(Scripted(script.unwrap_or_default().into()))
        }
    }

    /// What the store is told of pull requests and the signals, up to a quiet link.
    async fn told(streams: Vec<Vec<Option<SubscribeResponse>>>) -> Vec<&'static str> {
        let (queue, mut updates) = tokio::sync::mpsc::channel(32);
        let fake = Fake(Arc::new(Mutex::new(streams.into())));
        let mut subs = Subscriptions::new(fake, Router::default(), || {});
        follow_topics(&mut subs, &Updates::new(queue));
        let mut out = Vec::new();
        while let Ok(Some(update)) = tokio::time::timeout(Duration::from_secs(60), updates.recv()).await {
            match update {
                Update::Tree(TreeUpdate::PullsChanged) => out.push("pulls"),
                Update::Tree(TreeUpdate::Signal { .. }) => out.push("signal"),
                _ => {}
            }
        }
        out
    }

    #[tokio::test(start_paused = true)]
    async fn the_topic_passes_the_change_on_and_says_it_again_after_it_reopens() {
        let snapshot = SubscribeResponse { kind: Some(Kind::Snapshot(SnapshotEvent { sequence: 1, ..Default::default() })) };
        let changed = SubscribeResponse {
            kind: Some(Kind::Event(HostEvent { sequence: 2, r#type: "vendor_session.pulls_changed".into(), payload: vec![] })),
        };
        let open = told(vec![vec![Some(snapshot.clone()), Some(changed.clone())]]).await;
        assert_eq!(open, ["signal", "signal", "pulls"]);
        let reopened = told(vec![vec![Some(snapshot), Some(changed), None], vec![]]).await;
        assert_eq!(reopened, ["signal", "signal", "pulls", "pulls"]);
    }

    #[test]
    fn a_change_that_does_not_fit_the_queue_has_the_topic_read_again() {
        let (queue, _updates) = tokio::sync::mpsc::channel(1);
        let updates = Updates::new(queue);
        assert_eq!(updates.pulls_changed(), Flow::Continue);
        assert_eq!(updates.pulls_changed(), Flow::Resync);
    }

    #[test]
    fn only_its_own_event_says_pull_requests_changed() {
        let event =
            |kind: &str| SubscribeResponse { kind: Some(Kind::Event(HostEvent { sequence: 1, r#type: kind.into(), payload: vec![] })) };
        assert!(pulls_changed(&event("vendor_session.pulls_changed")));
        assert!(!pulls_changed(&event("vendor_session.activity")));
        assert!(!pulls_changed(&SubscribeResponse { kind: Some(Kind::Snapshot(SnapshotEvent::default())) }));
    }

    #[test]
    fn any_event_or_snapshot_is_a_signal_whatever_its_payload_and_type() {
        let event =
            |kind: &str| SubscribeResponse { kind: Some(Kind::Event(HostEvent { sequence: 1, r#type: kind.into(), payload: vec![0xff] })) };
        assert!(tree_signal(&event("vendor_session.activity")));
        assert!(tree_signal(&event("vendor_session.state")));
        assert!(tree_signal(&SubscribeResponse { kind: Some(Kind::Snapshot(SnapshotEvent::default())) }));
        assert!(!tree_signal(&SubscribeResponse { kind: Some(Kind::End(StreamEnd::default())) }));
        assert!(!tree_signal(&SubscribeResponse { kind: None }));
    }
}
