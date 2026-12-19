//! The link thread's loop: connect, serve the UI's commands while the subscription manager follows the
//! topics, and report a lost connection. It never reconnects on its own except while no host is running;
//! every other failure waits for the user's Retry, as the Electron app does. The router's cursors outlive
//! a connection, so a topic that was followed resumes after a Retry.

use std::future::pending;
use std::time::Duration;

use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::{unbounded_channel, Sender, UnboundedReceiver};

use super::client::HostClient;
use super::error::LinkError;
use super::model::LinkState;
use super::router::Router;
use super::subscriptions::{Flow, Handler, Subscriptions};
use super::topics::{self, transcript_change};
use super::{
    accounts_link, approvals_link, composer_link, preferences_link, rows_link, session_tree_link, vault_link, workspace_config_link,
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

    fn live(&self, session_id: String, live: super::Live) -> Flow {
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

pub async fn run(mut commands: UnboundedReceiver<Command>, updates: Updates) {
    let mut selected: Option<String> = None;
    let router = Router::default();
    loop {
        emit(&updates, LinkState::Connecting);
        let state = match HostClient::connect().await {
            Ok((client, handshake)) => {
                emit(&updates, LinkState::Connected { host_version: handshake.host_version });
                match serve(&client, &router, &mut commands, &updates, &mut selected).await {
                    Exit::Quit => return,
                    Exit::Lost => LinkState::Disconnected,
                }
            }
            Err(err) => state_of(&err),
        };
        let poll = state == LinkState::NotRunning;
        emit(&updates, state);
        let wait = async {
            if poll {
                tokio::time::sleep(POLL_NOT_RUNNING).await;
            } else {
                pending::<()>().await;
            }
        };
        tokio::pin!(wait);
        loop {
            tokio::select! {
                () = &mut wait => break,
                command = commands.recv() => match command {
                    None => return,
                    Some(Command::Retry) => break,
                    Some(Command::Select(id)) => selected = Some(id),
                    // There is nothing to read from; say so, or the UI waits for this read forever.
                    Some(Command::Rows(command)) => rows_link::refuse(&updates, command),
                    Some(Command::Accounts(command)) => accounts_link::refuse(&updates, command),
                    Some(Command::Vault(command)) => vault_link::refuse(&updates, command),
                    Some(Command::SessionTree(command)) => session_tree_link::refuse(&updates, command),
                    Some(Command::Composer(command)) => composer_link::refuse(&updates, command),
                    Some(Command::Approvals(command)) => updates.send(Update::Approvals(approvals_link::refused(&command))),
                    Some(Command::Preferences(command)) => preferences_link::refuse(&updates, command),
                    Some(Command::WorkspaceConfig(command)) => workspace_config_link::refuse(&updates, command),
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
    commands: &mut UnboundedReceiver<Command>,
    updates: &Updates,
    selected: &mut Option<String>,
) -> Exit {
    let (internal_tx, mut internal_rx) = unbounded_channel::<Internal>();
    let lost = internal_tx.clone();
    let mut subs = Subscriptions::new(client.clone(), router.clone(), move || drop(lost.send(Internal::Lost)));

    accounts_link::follow_topics(&mut subs, client, updates);
    vault_link::follow_topics(&mut subs, client, updates);
    session_tree_link::follow_topics(&mut subs, updates);
    // After a reconnect the transcript resumes from its cursor; the store reads the tail again when it hears `Resync`.
    let mut transcript: Option<String> = None;
    if let Some(id) = selected.clone() {
        open_session(&mut subs, &mut transcript, updates, &id, false);
    }

    loop {
        tokio::select! {
            () = client.closed() => return Exit::Lost,
            command = commands.recv() => match command {
                None => return Exit::Quit,
                Some(Command::Retry) => {}
                Some(Command::Select(id)) => {
                    open_session(&mut subs, &mut transcript, updates, &id, true);
                    *selected = Some(id);
                }
                Some(Command::Rows(command)) => rows_link::dispatch(client, updates, command),
                Some(Command::Accounts(command)) => accounts_link::dispatch(client, updates, command),
                Some(Command::Vault(command)) => vault_link::dispatch(client, updates, command),
                Some(Command::SessionTree(command)) => session_tree_link::dispatch(client, updates, command),
                Some(Command::Composer(command)) => composer_link::dispatch(client, updates, command),
                Some(Command::Approvals(command)) => approvals_link::dispatch(client, updates, command),
                Some(Command::Preferences(command)) => preferences_link::dispatch(client, updates, command),
                Some(Command::WorkspaceConfig(command)) => workspace_config_link::dispatch(client, updates, command),
            },
            message = internal_rx.recv() => match message {
                Some(Internal::Lost) | None => return Exit::Lost,
            },
        }
    }
}

/// Shows a session: its two topics are followed, `transcript:<id>` (durable items and turn states) and
/// `transcript-delta:<id>` (the text of the items being written). Rows are read by the store through `Command::Rows`.
/// `fresh` is a selection by the user, whose view starts empty, so the topics must start from a snapshot; a
/// reconnect keeps the view and resumes from the cursor, and tells the store to read the tail again.
fn open_session(subs: &mut Subscriptions<HostClient>, current: &mut Option<String>, updates: &Updates, id: &str, fresh: bool) {
    if let Some(old) = current.take() {
        subs.remove(&old);
        subs.remove(&topics::transcript_delta_topic(old.trim_start_matches("transcript:")));
    }
    let topic = topics::transcript_topic(id);
    let delta_topic = topics::transcript_delta_topic(id);
    if fresh {
        subs.forget(&topic);
        subs.forget(&delta_topic);
    }
    let (session_id, sink, resync) = (id.to_owned(), updates.clone(), updates.clone());
    let resync_id = id.to_owned();
    subs.add(
        &topic,
        Handler::new(
            move |message| match transcript_change(message) {
                Some(live) => sink.live(session_id.clone(), live),
                None => Flow::Continue,
            },
            move || resync.send(Update::Live { session_id: resync_id.clone(), live: super::Live::Resync }),
        ),
    );
    let (session_id, sink) = (id.to_owned(), updates.clone());
    subs.add(
        &delta_topic,
        Handler::new(
            move |message| match rows_link::delta_change(message) {
                Some(live) => sink.live(session_id.clone(), live),
                None => Flow::Continue,
            },
            || {},
        ),
    );
    *current = Some(topic);
}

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
