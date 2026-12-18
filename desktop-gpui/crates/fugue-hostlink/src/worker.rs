//! The link thread's loop: connect, serve the UI's commands while the subscription manager follows the
//! topics, and report a lost connection. It never reconnects on its own except while no host is running;
//! every other failure waits for the user's Retry, as the Electron app does. The router's cursors outlive
//! a connection, so a topic that was followed resumes after a Retry.

use std::future::pending;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::{unbounded_channel, Sender, UnboundedReceiver, UnboundedSender};

use super::client::HostClient;
use super::error::LinkError;
use super::model::LinkState;
use super::router::Router;
use super::subscriptions::{Flow, Handler, Subscriptions};
use super::topics::{self, session_list_moved, transcript_change, TOPIC_VENDOR_SESSIONS};
use super::{accounts_link, vault_link};
use super::{Command, Update};

/// While no host runs, look again this often, so starting the host brings the app up without a click.
const POLL_NOT_RUNNING: Duration = Duration::from_secs(3);
/// A burst of session events costs one read of the list, not one per event.
const REFRESH_SETTLE: Duration = Duration::from_millis(200);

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
    SessionsMoved,
    RefreshDone,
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
                    // There is nothing to read from; say so, or the UI waits for this page forever.
                    Some(Command::LoadOlder { session_id, .. }) => updates.send(Update::PageFailed { session_id }),
                    Some(Command::Accounts(command)) => accounts_link::refuse(&updates, command),
                    Some(Command::Vault(command)) => vault_link::refuse(&updates, command),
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

#[derive(Default)]
struct Refresh {
    running: bool,
    dirty: bool,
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
    let mut refresh = Refresh::default();

    let moved = internal_tx.clone();
    subs.add(
        TOPIC_VENDOR_SESSIONS,
        Handler::new(
            move |message| {
                if !session_list_moved(&message) || moved.send(Internal::SessionsMoved).is_ok() {
                    Flow::Continue
                } else {
                    Flow::Stop
                }
            },
            // A session event the UI never saw: the list is read again.
            {
                let moved = internal_tx.clone();
                move || drop(moved.send(Internal::SessionsMoved))
            },
        ),
    );
    accounts_link::follow_topics(&mut subs, client, updates);
    vault_link::follow_topics(&mut subs, client, updates);
    start_refresh(&mut refresh, client, updates, &internal_tx);
    // After a reconnect the transcript resumes from its cursor; the newest page is read again either way.
    let mut transcript: Option<String> = None;
    if let Some(id) = selected.clone() {
        open_session(&mut subs, &mut transcript, client, updates, &internal_tx, &id, false);
    }

    loop {
        tokio::select! {
            () = client.closed() => return Exit::Lost,
            command = commands.recv() => match command {
                None => return Exit::Quit,
                Some(Command::Retry) => {}
                Some(Command::Select(id)) => {
                    open_session(&mut subs, &mut transcript, client, updates, &internal_tx, &id, true);
                    *selected = Some(id);
                }
                Some(Command::LoadOlder { session_id, before_sequence }) => {
                    spawn_page(client, updates, internal_tx.clone(), session_id, before_sequence);
                }
                Some(Command::Accounts(command)) => accounts_link::dispatch(client, updates, command),
                Some(Command::Vault(command)) => vault_link::dispatch(client, updates, command),
            },
            message = internal_rx.recv() => match message {
                Some(Internal::SessionsMoved) if refresh.running => refresh.dirty = true,
                Some(Internal::SessionsMoved) => start_refresh(&mut refresh, client, updates, &internal_tx),
                Some(Internal::RefreshDone) => {
                    refresh.running = false;
                    if std::mem::take(&mut refresh.dirty) {
                        start_refresh(&mut refresh, client, updates, &internal_tx);
                    }
                }
                Some(Internal::Lost) | None => return Exit::Lost,
            },
        }
    }
}

fn start_refresh(refresh: &mut Refresh, client: &HostClient, updates: &Updates, internal: &UnboundedSender<Internal>) {
    refresh.running = true;
    let (client, updates, internal) = (client.clone(), updates.clone(), internal.clone());
    tokio::spawn(async move {
        match tokio::try_join!(client.list_sessions(), client.list_workspaces()) {
            Ok((sessions, workspaces)) => {
                updates.send(Update::Sessions { sessions, workspaces });
            }
            Err(LinkError::Unavailable) => {
                let _ = internal.send(Internal::Lost);
                return;
            }
            // A refused read leaves the list as it was; the next session event reads it again.
            Err(_) => {}
        }
        tokio::time::sleep(REFRESH_SETTLE).await;
        let _ = internal.send(Internal::RefreshDone);
    });
}

/// Shows a session: its newest page is read and its transcript topic followed. `fresh` is a selection by
/// the user, whose view starts empty, so the topic must start from a snapshot; a reconnect keeps the view
/// and resumes from the cursor.
fn open_session(
    subs: &mut Subscriptions<HostClient>,
    current: &mut Option<String>,
    client: &HostClient,
    updates: &Updates,
    internal: &UnboundedSender<Internal>,
    id: &str,
    fresh: bool,
) {
    if let Some(old) = current.take() {
        subs.remove(&old);
    }
    let topic = topics::transcript_topic(id);
    if fresh {
        subs.forget(&topic);
    }
    spawn_page(client, updates, internal.clone(), id.to_owned(), 0);
    let (session_id, sink) = (id.to_owned(), updates.clone());
    let (page_client, page_updates, page_internal, page_session) = (client.clone(), updates.clone(), internal.clone(), id.to_owned());
    subs.add(
        &topic,
        Handler::new(
            move |message| match transcript_change(message) {
                Some(live) => sink.live(session_id.clone(), live),
                None => Flow::Continue,
            },
            move || spawn_page(&page_client, &page_updates, page_internal.clone(), page_session.clone(), 0),
        ),
    );
    *current = Some(topic);
}

fn spawn_page(client: &HostClient, updates: &Updates, internal: UnboundedSender<Internal>, session_id: String, before_sequence: u64) {
    let (client, updates) = (client.clone(), updates.clone());
    tokio::spawn(async move {
        let started = Instant::now();
        let update = match client.transcript_page(&session_id, before_sequence).await {
            Ok(page) => {
                Update::Page { session_id, before_sequence, entries: page.entries, has_more: page.has_more, took: started.elapsed() }
            }
            Err(LinkError::Unavailable) => {
                if before_sequence != 0 {
                    updates.send(Update::PageFailed { session_id });
                }
                let _ = internal.send(Internal::Lost);
                return;
            }
            Err(_) => Update::PageFailed { session_id },
        };
        updates.send(update);
    });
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
