//! The watch streams against a scripted host, on the paused clock.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::mpsc::{channel, Receiver};

use super::*;
use crate::error::HostError;
use crate::pb::uiactions as pb;

type Step = Result<Option<WatchResponse>, LinkError>;

/// The workspace and the screens of a stream that was opened, and when.
type Open = (String, Vec<String>, Instant);

#[derive(Clone, Default)]
struct Fake {
    opens: Arc<Mutex<Vec<Open>>>,
    /// What the next streams say, one list each. A stream with nothing left stays open.
    scripts: Arc<Mutex<VecDeque<Vec<Step>>>>,
    open_errors: Arc<Mutex<VecDeque<LinkError>>>,
    alive: Arc<AtomicUsize>,
}

struct Scripted(VecDeque<Step>, Arc<AtomicUsize>);

impl Drop for Scripted {
    fn drop(&mut self) {
        self.1.fetch_sub(1, Ordering::SeqCst);
    }
}

impl WatchEvents for Scripted {
    async fn next(&mut self) -> Step {
        match self.0.pop_front() {
            Some(step) => step,
            None => std::future::pending().await,
        }
    }
}

fn locked<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

impl WatchSource for Fake {
    type Events = Scripted;
    async fn open(&self, ask: &Ask) -> Result<Scripted, LinkError> {
        locked(&self.opens).push((ask.workspace_id.clone(), ask.screens.clone(), Instant::now()));
        if let Some(error) = locked(&self.open_errors).pop_front() {
            return Err(error);
        }
        self.alive.fetch_add(1, Ordering::SeqCst);
        Ok(Scripted(locked(&self.scripts).pop_front().unwrap_or_default().into(), self.alive.clone()))
    }
}

impl Fake {
    fn script(self, steps: Vec<Step>) -> Self {
        locked(&self.scripts).push_back(steps);
        self
    }

    fn workspaces(&self) -> Vec<String> {
        locked(&self.opens).iter().map(|open| open.0.clone()).collect()
    }

    /// Seconds between the first open and each one.
    fn times(&self) -> Vec<f32> {
        let opens = locked(&self.opens);
        opens.iter().map(|open| open.2.duration_since(opens[0].2).as_secs_f32()).collect()
    }

    fn alive(&self) -> usize {
        self.alive.load(Ordering::SeqCst)
    }
}

struct Rig {
    watches: Watches<Fake>,
    seen: Receiver<Update>,
    lost: Arc<AtomicUsize>,
}

fn rig(fake: &Fake, wanted: &Wanted) -> Rig {
    let (queue, seen) = channel(64);
    let lost = Arc::new(AtomicUsize::new(0));
    let counted = lost.clone();
    let watches = Watches::new(fake.clone(), Updates::new(queue), wanted.clone(), move || {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    Rig { watches, seen, lost }
}

/// The owner and request id of the next request handed out.
async fn next(seen: &mut Receiver<Update>) -> (u64, String, String) {
    match seen.recv().await {
        Some(Update::Agent(AgentUpdate::Request { owner, request })) => (owner, request.request_id.clone(), request.workspace_id.clone()),
        _ => (0, String::new(), String::new()),
    }
}

async fn later(seconds: u64) {
    tokio::time::sleep(Duration::from_secs(seconds)).await;
}

fn message(request_id: &str) -> Step {
    let event = pb::UiEvent {
        request_id: request_id.into(),
        session_id: "sess-1".into(),
        screen: "example.editor".into(),
        load: pb::UiLoad::Auto.into(),
        expires_at: Some(prost_types::Timestamp { seconds: 100, nanos: 0 }),
        ..Default::default()
    };
    Ok(Some(WatchResponse { event: Some(event) }))
}

fn refused(code: &str) -> LinkError {
    LinkError::Refused(Box::new(HostError { code: code.into(), detail: None }))
}

#[tokio::test(start_paused = true)]
async fn each_window_watches_its_workspace_and_takes_its_own_requests() {
    let bad = Ok(Some(WatchResponse { event: Some(pb::UiEvent::default()) }));
    let fake = Fake::default().script(vec![bad, message("one")]).script(vec![message("two")]);
    let mut rig = rig(&fake, &Wanted::default());
    rig.watches.watch(7, "ws-a".into(), vec!["example.editor".into()]);
    assert_eq!(next(&mut rig.seen).await, (7, "one".into(), "ws-a".into()), "the bad one is dropped, the stream goes on");
    rig.watches.watch(8, "ws-b".into(), Vec::new());
    assert_eq!(next(&mut rig.seen).await, (8, "two".into(), "ws-b".into()));
    assert_eq!(fake.alive(), 2);
    assert_eq!(locked(&fake.opens)[0].1, ["example.editor"]);
}

#[tokio::test(start_paused = true)]
async fn a_new_ask_closes_the_old_stream_and_unwatch_closes_the_last() {
    let fake = Fake::default();
    let mut rig = rig(&fake, &Wanted::default());
    rig.watches.watch(1, "ws-a".into(), Vec::new());
    later(1).await;
    rig.watches.watch(1, "ws-b".into(), Vec::new());
    later(1).await;
    assert_eq!((fake.workspaces(), fake.alive()), (vec!["ws-a".to_owned(), "ws-b".to_owned()], 1));
    rig.watches.unwatch(1);
    later(1).await;
    assert_eq!(fake.alive(), 0);
    assert!(rig.watches.wanted.lock().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_stream_that_ends_is_opened_again_with_growing_pauses() {
    let fake = Fake::default().script(vec![Ok(None)]).script(vec![Ok(None)]).script(vec![Err(refused("unavailable"))]);
    let mut rig = rig(&fake, &Wanted::default());
    rig.watches.watch(1, "ws-a".into(), Vec::new());
    later(60).await;
    assert_eq!(fake.times(), [0.0, 0.5, 1.5, 3.5]);
    assert_eq!((fake.alive(), rig.lost.load(Ordering::SeqCst)), (1, 0));
}

#[tokio::test(start_paused = true)]
async fn a_refusal_that_cannot_change_ends_the_watch() {
    for code in ["permission_denied", "invalid_argument", "unimplemented"] {
        let fake = Fake::default();
        locked(&fake.open_errors).push_back(refused(code));
        let mut rig = rig(&fake, &Wanted::default());
        rig.watches.watch(1, "ws-a".into(), Vec::new());
        later(60).await;
        assert_eq!(fake.workspaces().len(), 1, "{code}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_connection_is_reported_and_the_next_one_watches_again() {
    let wanted = Wanted::default();
    let fake = Fake::default().script(vec![Err(LinkError::Unavailable)]);
    let mut first = rig(&fake, &wanted);
    first.watches.watch(1, "ws-a".into(), vec!["example.editor".into()]);
    later(60).await;
    assert_eq!((fake.workspaces().len(), first.lost.load(Ordering::SeqCst)), (1, 1));
    drop(first);
    // While there is no connection, the window moves on and another opens and closes.
    let (queue, _seen) = channel(8);
    let updates = Updates::new(queue);
    let ask = |owner, workspace: &str| AgentCommand::Watch { owner, workspace_id: workspace.into(), screens: Vec::new() };
    offline(&wanted, &updates, ask(1, "ws-b"));
    offline(&wanted, &updates, ask(2, "ws-c"));
    offline(&wanted, &updates, AgentCommand::Unwatch { owner: 2 });
    let second = rig(&fake, &wanted);
    later(1).await;
    assert_eq!(fake.workspaces(), ["ws-a", "ws-b"]);
    assert_eq!(fake.alive(), 1);
    drop(second);
    later(1).await;
    assert_eq!(fake.alive(), 0, "the streams end with their connection");
}

#[tokio::test(start_paused = true)]
async fn a_read_with_no_connection_is_answered_as_a_failure() {
    let (queue, mut seen) = channel(8);
    let get = AgentCommand::Get { owner: 3, workspace_id: "ws".into(), request_id: "req-9".into() };
    offline(&Wanted::default(), &Updates::new(queue), get);
    let Ok(Update::Agent(AgentUpdate::Got { owner, request_id, result })) = seen.try_recv() else {
        panic!("no answer");
    };
    assert_eq!((owner, request_id.as_str()), (3, "req-9"));
    assert_eq!(result.err().map(|failure| failure.code), Some("unavailable".to_owned()));
}
