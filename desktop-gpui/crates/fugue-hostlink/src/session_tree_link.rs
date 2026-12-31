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
use super::subscriptions::{Flow, Handler, Subscriptions};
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
pub fn follow_topics(subs: &mut Subscriptions<HostClient>, updates: &Updates) {
    for topic in [TOPIC_VENDOR_SESSIONS, TOPIC_INTERACTION, TOPIC_WORKSPACES] {
        let (on_message, on_resync) = (updates.clone(), updates.clone());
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
                move || {
                    on_resync.send(Update::Tree(TreeUpdate::Signal { workspaces, interaction }));
                    if sessions {
                        on_resync.send(Update::Tree(TreeUpdate::PullsChanged));
                    }
                },
            ),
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
    use super::*;
    use crate::pb::host::{HostEvent, SnapshotEvent, StreamEnd};

    #[test]
    fn each_read_takes_a_higher_number_than_the_one_before() {
        let (a, b, c) = (next_seq(), next_seq(), next_seq());
        assert!(a < b && b < c);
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
