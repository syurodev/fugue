//! The link thread's loop: connect, serve the UI's commands while the subscription manager follows the
//! topics, and report a lost connection. After a connection is lost it is dialled again on its own, at short
//! waits, until one connects (FUG-662): a host that is gone then reads as not running, which the app may start
//! again, and a host that lives is simply connected to. While no host runs it looks again every few seconds. A host
//! that is not trusted or speaks another version, and a first connection that fails, wait for the user's Retry, as
//! in the Electron app. The router's cursors outlive a connection, so a topic that was followed resumes on the next
//! one.

use std::future::pending;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::{unbounded_channel, Sender, UnboundedReceiver};

use super::client::HostClient;
use super::error::LinkError;
use super::model::LinkState;
use super::recovery::Recovery;
use super::router::Router;
use super::subscriptions::{Flow, Subscriptions};
use super::{
    accounts_link, agent_link, approvals_link, code_link, composer_link, controls_link, database_link, follow, layout_link,
    preferences_link, rows_link, session_tree_link, subagents_link, vault_link, workspace_config_link,
};
use super::{Command, Update};

/// While no host runs, look again this often, so starting the host brings the app up without a click.
const POLL_NOT_RUNNING: Duration = Duration::from_secs(3);

/// The bounded queue to the UI thread. It never blocks the link: a live item that does not fit is dropped
/// and its topic is read again (the host answers with a snapshot, which coalesces whatever was lost, and
/// the topic's owner reads what the snapshot does not hold); any other update is rare and bounded by the
/// UI's own requests, so it waits in a task.
#[derive(Clone)]
pub struct Updates {
    queue: Sender<Update>,
}

impl Updates {
    pub fn new(queue: Sender<Update>) -> Self {
        Self { queue }
    }

    pub(crate) fn send(&self, update: Update) {
        if let Err(TrySendError::Full(update)) = self.queue.try_send(update) {
            let queue = self.queue.clone();
            tokio::spawn(async move {
                let _ = queue.send(update).await;
            });
        }
        // A closed queue means the app is exiting.
    }

    /// As `send`, but waits for room, so that what one task sends arrives in the order it sent it. Only for a task of
    /// its own: the link's loop must not wait on the UI.
    pub(crate) async fn send_in_order(&self, update: Update) {
        // A closed queue means the app is exiting.
        let _ = self.queue.send(update).await;
    }

    /// A topic message for the accounts: dropped when the queue is full, and the topic is read again.
    pub(crate) fn accounts(&self, update: super::accounts::AccountsUpdate) -> Flow {
        match self.queue.try_send(Update::Accounts(update)) {
            Ok(()) => Flow::Continue,
            Err(TrySendError::Full(_)) => Flow::Resync,
            Err(TrySendError::Closed(_)) => Flow::Stop,
        }
    }

    /// A topic message that says the session tree may have moved: dropped when the queue is full, and the
    /// topic is read again (its resync sends the signal through the waiting path).
    pub(crate) fn tree_signal(&self, workspaces: bool, interaction: bool) -> Flow {
        match self.queue.try_send(Update::Tree(super::session_tree::TreeUpdate::Signal { workspaces, interaction })) {
            Ok(()) => Flow::Continue,
            Err(TrySendError::Full(_)) => Flow::Resync,
            Err(TrySendError::Closed(_)) => Flow::Stop,
        }
    }

    /// Pull requests changed: dropped when the queue is full, and the topic is read again, which says it again.
    pub(crate) fn pulls_changed(&self) -> Flow {
        match self.queue.try_send(Update::Tree(super::session_tree::TreeUpdate::PullsChanged)) {
            Ok(()) => Flow::Continue,
            Err(TrySendError::Full(_)) => Flow::Resync,
            Err(TrySendError::Closed(_)) => Flow::Stop,
        }
    }

    pub(crate) fn live(&self, session_id: String, live: super::Live) -> Flow {
        match self.queue.try_send(Update::Live { session_id, live }) {
            Ok(()) => Flow::Continue,
            Err(TrySendError::Full(_)) => Flow::Resync,
            Err(TrySendError::Closed(_)) => Flow::Stop,
        }
    }
}

enum Exit {
    Quit,
    Lost,
}

/// Messages from the link's own tasks back to the serve loop.
enum Internal {
    Lost,
}

pub async fn run(commands: UnboundedReceiver<Command>, updates: Updates) {
    let router = Router::default();
    let shared = router.clone();
    let noes = agent_link::Noes::default();
    let kept = noes.clone();
    let host = async |commands: &mut UnboundedReceiver<Command>, updates: &Updates, followed: &mut Vec<String>| {
        let (client, handshake) = HostClient::connect().await?;
        emit(updates, LinkState::Connected { host_version: handshake.host_version });
        let came_up = now();
        Ok((came_up, serve(&client, &shared, &noes, commands, updates, followed).await))
    };
    drive(host, router, kept, commands, updates).await;
}

/// The runtime's clock, which a test can move.
fn now() -> Instant {
    tokio::time::Instant::now().into_std()
}

/// One connection after another: `host` connects and serves until the connection ends, and says when it came up.
async fn drive<H>(mut host: H, router: Router, noes: agent_link::Noes, mut commands: UnboundedReceiver<Command>, updates: Updates)
where
    H: AsyncFnMut(&mut UnboundedReceiver<Command>, &Updates, &mut Vec<String>) -> Result<(Instant, Exit), LinkError>,
{
    // The sessions the UI asked to follow, kept across connections and applied on connect.
    let mut followed: Vec<String> = Vec::new();
    // Paces the dials after a lost connection.
    let mut recovery = Recovery::default();
    // A connection was lost and none was made since: every failure to dial is tried again.
    let mut recovering = false;
    loop {
        emit(&updates, LinkState::Connecting);
        let state = match host(&mut commands, &updates, &mut followed).await {
            Ok((_, Exit::Quit)) => return,
            Ok((came_up, Exit::Lost)) => {
                recovery.up(came_up);
                recovering = true;
                LinkState::Disconnected
            }
            Err(err) => state_of(&err),
        };
        let again = match state {
            LinkState::NotRunning => Some(POLL_NOT_RUNNING),
            LinkState::Disconnected if recovering => Some(recovery.next_wait(now())),
            _ => None,
        };
        emit(&updates, state);
        let wait = async {
            match again {
                Some(after) => tokio::time::sleep(after).await,
                None => pending::<()>().await,
            }
        };
        tokio::pin!(wait);
        loop {
            tokio::select! {
                () = &mut wait => break,
                command = commands.recv() => match command {
                    None => return,
                    Some(Command::Retry) => {
                        recovery.reset();
                        break;
                    }
                    Some(Command::Follow(ids)) => follow::keep(&router, &mut followed, &updates, ids),
                    // There is nothing to read from; say so, or the UI waits for this read forever.
                    Some(Command::Rows(command)) => rows_link::refuse(&updates, command),
                    Some(Command::Subagents(command)) => subagents_link::refuse(&updates, command),
                    Some(Command::Accounts(command)) => accounts_link::refuse(&updates, command),
                    Some(Command::Vault(command)) => vault_link::refuse(&updates, command),
                    Some(Command::Database(command)) => database_link::refuse(&updates, command),
                    Some(Command::SessionTree(command)) => session_tree_link::refuse(&updates, command),
                    Some(Command::Composer(command)) => composer_link::refuse(&updates, command),
                    Some(Command::Controls(command)) => controls_link::refuse(&updates, command),
                    Some(Command::Approvals(command)) => updates.send(Update::Approvals(approvals_link::refused(&command))),
                    Some(Command::Preferences(command)) => preferences_link::refuse(&updates, command),
                    Some(Command::WorkspaceConfig(command)) => workspace_config_link::refuse(&updates, command),
                    Some(Command::Layout(command)) => layout_link::refuse(&updates, command),
                    Some(Command::Code(command)) => code_link::refuse(&updates, command),
                    Some(Command::Agent(command)) => agent_link::offline(&noes, &updates, command),
                },
            }
        }
    }
}

fn emit(updates: &Updates, state: LinkState) {
    // The UI side closing the channel means the app is exiting.
    updates.send(Update::Link(state));
}

fn state_of(err: &LinkError) -> LinkState {
    match err {
        LinkError::NotRunning => LinkState::NotRunning,
        LinkError::Untrusted(reason) => LinkState::Untrusted(reason.describe()),
        LinkError::VersionMismatch { host_versions } => LinkState::VersionMismatch { host_versions: host_versions.clone() },
        _ => LinkState::Disconnected,
    }
}

async fn serve(
    client: &HostClient,
    router: &Router,
    noes: &agent_link::Noes,
    commands: &mut UnboundedReceiver<Command>,
    updates: &Updates,
    followed: &mut Vec<String>,
) -> Exit {
    let (internal_tx, mut internal_rx) = unbounded_channel::<Internal>();
    let lost = internal_tx.clone();
    let mut subs = Subscriptions::new(client.clone(), router.clone(), move || drop(lost.send(Internal::Lost)));

    accounts_link::follow_topics(&mut subs, client, updates);
    vault_link::follow_topics(&mut subs, client, updates);
    session_tree_link::follow_topics(&mut subs, updates);
    code_link::follow_topics(&mut subs, updates);
    follow::resume(&mut subs, updates, followed);
    let lost = internal_tx.clone();
    let mut watches = agent_link::Watches::new(client.clone(), updates.clone(), move || drop(lost.send(Internal::Lost)));
    // Polled here and not spawned, so that it stops with the connection.
    let telling = agent_link::tell(client.clone(), noes.clone());
    tokio::pin!(telling);

    loop {
        tokio::select! {
            () = client.closed() => return Exit::Lost,
            never = &mut telling => match never {},
            command = commands.recv() => match command {
                None => return Exit::Quit,
                Some(Command::Retry) => {}
                Some(Command::Follow(ids)) => follow::apply(&mut subs, updates, followed, ids),
                Some(Command::Rows(command)) => rows_link::dispatch(client, updates, command),
                Some(Command::Subagents(command)) => subagents_link::dispatch(client, updates, command),
                Some(Command::Accounts(command)) => accounts_link::dispatch(client, updates, command),
                Some(Command::Vault(command)) => vault_link::dispatch(client, updates, command),
                Some(Command::Database(command)) => database_link::dispatch(client, updates, command),
                Some(Command::SessionTree(command)) => session_tree_link::dispatch(client, updates, command),
                Some(Command::Composer(command)) => composer_link::dispatch(client, updates, command),
                Some(Command::Controls(command)) => controls_link::dispatch(client, updates, command),
                Some(Command::Approvals(command)) => approvals_link::dispatch(client, updates, command),
                Some(Command::Preferences(command)) => preferences_link::dispatch(client, updates, command),
                Some(Command::WorkspaceConfig(command)) => workspace_config_link::dispatch(client, updates, command),
                Some(Command::Layout(command)) => layout_link::dispatch(client, updates, command),
                Some(Command::Code(command)) => code_link::dispatch(client, updates, command),
                Some(Command::Agent(command)) => agent_link::dispatch(client, updates, &mut watches, noes, command),
            },
            message = internal_rx.recv() => match message {
                Some(Internal::Lost) | None => return Exit::Lost,
            },
        }
    }
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod reconnect_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Live;

    fn snapshot() -> Live {
        Live::Snapshot { entries: Vec::new(), content_locked: false }
    }

    #[test]
    fn a_full_queue_asks_for_a_resync_and_a_closed_one_stops() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let updates = Updates::new(tx);
        assert!(matches!(updates.live("s".into(), snapshot()), Flow::Continue));
        assert!(matches!(updates.live("s".into(), snapshot()), Flow::Resync));
        rx.close();
        assert!(matches!(updates.live("s".into(), snapshot()), Flow::Stop));
    }
}
