//! The link thread's loop: connect, serve the UI's commands while following two topics, and report a
//! lost connection. It never reconnects on its own except while no host is running; every other failure
//! waits for the user's Retry, as the Electron app does.

use std::future::pending;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::{unbounded_channel, Sender, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;

use super::client::HostClient;
use super::error::LinkError;
use super::model::LinkState;
use super::pb::host::SubscribeResponse;
use super::topics::{self, session_list_moved, transcript_change, TOPIC_VENDOR_SESSIONS};
use super::{Command, Update};

/// While no host runs, look again this often, so starting the host brings the app up without a click.
const POLL_NOT_RUNNING: Duration = Duration::from_secs(3);
/// Pause before a topic is subscribed again after its stream ended; the host answers with a fresh snapshot.
/// It doubles on each attempt that got no message, up to the cap, and starts over after a message.
const RESUBSCRIBE_DELAY: Duration = Duration::from_millis(500);
const RESUBSCRIBE_DELAY_MAX: Duration = Duration::from_secs(30);
/// A burst of session events costs one read of the list, not one per event.
const REFRESH_SETTLE: Duration = Duration::from_millis(200);

/// The bounded queue to the UI thread. It never blocks the link: a live item that does not fit is dropped
/// and the stream is resubscribed (the host answers with a snapshot, which coalesces whatever was lost);
/// any other update is rare and bounded by the UI's own requests, so it waits in a task.
#[derive(Clone)]
pub struct Updates {
    queue: Sender<Update>,
}

/// What a stream's consumer wants next.
enum Flow {
    Continue,
    /// An item was dropped: read the topic again from a fresh snapshot.
    Resync,
    Stop,
}

impl Updates {
    pub fn new(queue: Sender<Update>) -> Self {
        Self { queue }
    }

    fn send(&self, update: Update) {
        if let Err(TrySendError::Full(update)) = self.queue.try_send(update) {
            let queue = self.queue.clone();
            tokio::spawn(async move {
                let _ = queue.send(update).await;
            });
        }
        // A closed queue means the app is exiting.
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
    loop {
        emit(&updates, LinkState::Connecting);
        let state = match HostClient::connect().await {
            Ok((client, handshake)) => {
                emit(&updates, LinkState::Connected { host_version: handshake.host_version });
                match serve(&client, &mut commands, &updates, &mut selected).await {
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

/// Owns the tasks of one connection; dropping it stops them, which cancels their streams on the wire.
#[derive(Default)]
struct Tasks {
    sessions: Option<JoinHandle<()>>,
    transcript: Option<JoinHandle<()>>,
}

impl Drop for Tasks {
    fn drop(&mut self) {
        for task in [self.sessions.take(), self.transcript.take()].into_iter().flatten() {
            task.abort();
        }
    }
}

#[derive(Default)]
struct Refresh {
    running: bool,
    dirty: bool,
}

async fn serve(client: &HostClient, commands: &mut UnboundedReceiver<Command>, updates: &Updates, selected: &mut Option<String>) -> Exit {
    let (internal_tx, mut internal_rx) = unbounded_channel::<Internal>();
    let mut tasks = Tasks::default();
    let mut refresh = Refresh::default();

    let moved = internal_tx.clone();
    tasks.sessions = Some(tokio::spawn(follow(
        client.clone(),
        TOPIC_VENDOR_SESSIONS.to_owned(),
        internal_tx.clone(),
        move |message| {
            if !session_list_moved(&message) || moved.send(Internal::SessionsMoved).is_ok() {
                Flow::Continue
            } else {
                Flow::Stop
            }
        },
        || {},
    )));
    start_refresh(&mut refresh, client, updates, &internal_tx);
    if let Some(id) = selected.clone() {
        open_session(&mut tasks, client, updates, &internal_tx, &id);
    }

    loop {
        tokio::select! {
            () = client.closed() => return Exit::Lost,
            command = commands.recv() => match command {
                None => return Exit::Quit,
                Some(Command::Retry) => {}
                Some(Command::Select(id)) => {
                    open_session(&mut tasks, client, updates, &internal_tx, &id);
                    *selected = Some(id);
                }
                Some(Command::LoadOlder { session_id, before_sequence }) => {
                    spawn_page(client, updates, internal_tx.clone(), session_id, before_sequence);
                }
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

fn open_session(tasks: &mut Tasks, client: &HostClient, updates: &Updates, internal: &UnboundedSender<Internal>, id: &str) {
    if let Some(old) = tasks.transcript.take() {
        old.abort();
    }
    spawn_page(client, updates, internal.clone(), id.to_owned(), 0);
    let (session_id, sink) = (id.to_owned(), updates.clone());
    let (page_client, page_updates, page_internal, page_session) = (client.clone(), updates.clone(), internal.clone(), id.to_owned());
    tasks.transcript = Some(tokio::spawn(follow(
        client.clone(),
        topics::transcript_topic(id),
        internal.clone(),
        move |message| match transcript_change(message) {
            Some(live) => sink.live(session_id.clone(), live),
            None => Flow::Continue,
        },
        move || spawn_page(&page_client, &page_updates, page_internal.clone(), page_session.clone(), 0),
    )));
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

/// A refusal that retrying cannot fix: the topic does not exist, or this client may not read it.
fn is_final(code: &str) -> bool {
    matches!(code, "not_found" | "permission_denied")
}

/// Follows one topic for as long as the connection lives: each message goes to `on_message` (which says
/// whether to go on, read again or stop), and a stream that ends is opened again from a fresh snapshot,
/// with a growing pause when the host keeps ending it.
///
/// `on_resync` runs before the topic is read again after a dropped item. The host's snapshot holds only
/// open items, so what was dropped (a closed item, a moved sequence) is recovered by the caller reading
/// the newest page again.
async fn follow(
    client: HostClient,
    topic: String,
    internal: UnboundedSender<Internal>,
    on_message: impl Fn(SubscribeResponse) -> Flow,
    on_resync: impl Fn(),
) {
    let mut delay = RESUBSCRIBE_DELAY;
    loop {
        match client.subscribe(&topic).await {
            Ok(mut stream) => loop {
                match stream.next().await {
                    Ok(Some(message)) => {
                        delay = RESUBSCRIBE_DELAY;
                        match on_message(message) {
                            Flow::Continue => {}
                            Flow::Resync => {
                                on_resync();
                                break;
                            }
                            Flow::Stop => return,
                        }
                    }
                    Err(LinkError::Refused { code, .. }) if is_final(&code) => return,
                    Ok(None) | Err(LinkError::Refused { .. } | LinkError::Protocol(_)) => break,
                    Err(_) => {
                        let _ = internal.send(Internal::Lost);
                        return;
                    }
                }
            },
            Err(LinkError::Unavailable) => {
                let _ = internal.send(Internal::Lost);
                return;
            }
            Err(LinkError::Refused { code, .. }) if is_final(&code) => return,
            Err(_) => {}
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(RESUBSCRIBE_DELAY_MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hostlink::Live;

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
