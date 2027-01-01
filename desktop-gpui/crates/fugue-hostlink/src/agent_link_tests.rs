//! The watch streams against a scripted host, on the paused clock.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::mpsc::{channel, Receiver};

use super::*;
use crate::error::HostError;
use crate::pb::host::ErrorDetail;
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

fn rig(fake: &Fake) -> Rig {
    rig_with(fake, 64)
}

fn rig_with(fake: &Fake, room: usize) -> Rig {
    let (queue, seen) = channel(room);
    let lost = Arc::new(AtomicUsize::new(0));
    let counted = lost.clone();
    let watches = Watches::new(fake.clone(), Updates::new(queue), move || {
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
    let mut rig = rig(&fake);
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
    let mut rig = rig(&fake);
    rig.watches.watch(1, "ws-a".into(), Vec::new());
    later(1).await;
    rig.watches.watch(1, "ws-b".into(), Vec::new());
    later(1).await;
    assert_eq!((fake.workspaces(), fake.alive()), (vec!["ws-a".to_owned(), "ws-b".to_owned()], 1));
    rig.watches.unwatch(1);
    later(1).await;
    assert_eq!(fake.alive(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_stream_that_ends_is_opened_again_with_growing_pauses() {
    let fake = Fake::default().script(vec![Ok(None)]).script(vec![Ok(None)]).script(vec![Err(refused("unavailable"))]);
    let mut rig = rig(&fake);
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
        let mut rig = rig(&fake);
        rig.watches.watch(1, "ws-a".into(), Vec::new());
        later(60).await;
        assert_eq!(fake.workspaces().len(), 1, "{code}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_connection_is_reported_and_the_next_one_watches_only_when_asked() {
    let fake = Fake::default().script(vec![Err(LinkError::Unavailable)]);
    let mut first = rig(&fake);
    first.watches.watch(1, "ws-a".into(), vec!["example.editor".into()]);
    later(60).await;
    assert_eq!((fake.workspaces().len(), first.lost.load(Ordering::SeqCst)), (1, 1));
    drop(first);
    let (queue, _seen) = channel(8);
    let (updates, noes) = (Updates::new(queue), Noes::default());
    offline(&noes, &updates, AgentCommand::Watch { owner: 1, workspace_id: "ws-b".into(), screens: Vec::new() });
    // The app has not read the vault yet: an event taken now would be said as delivered and dropped.
    let mut second = rig(&fake);
    later(60).await;
    assert_eq!((fake.workspaces(), fake.alive()), (vec!["ws-a".to_owned()], 0));
    second.watches.watch(1, "ws-b".into(), Vec::new());
    later(1).await;
    assert_eq!(fake.alive(), 1);
    drop(second);
    later(1).await;
    assert_eq!(fake.alive(), 0, "the streams end with their connection");
}

#[tokio::test(start_paused = true)]
async fn what_one_stream_says_arrives_in_its_order_when_the_app_is_slow() {
    let fake = Fake::default().script(vec![message("one"), message("two"), message("three")]);
    let mut rig = rig_with(&fake, 1);
    rig.watches.watch(1, "ws-a".into(), Vec::new());
    later(1).await;
    for expected in ["one", "two", "three"] {
        assert_eq!(next(&mut rig.seen).await.1, expected);
    }
}

/// A host that is told noes: what it heard and when, and how it answers, one answer each.
#[derive(Clone, Default)]
struct Told {
    heard: Arc<Mutex<Vec<(String, Instant)>>>,
    answers: Arc<Mutex<VecDeque<LinkError>>>,
}

impl MuteSink for Told {
    async fn mute(&self, request: MuteUiSessionRequest) -> Result<(), LinkError> {
        locked(&self.heard).push((request.session_id, Instant::now()));
        locked(&self.answers).pop_front().map_or(Ok(()), Err)
    }
}

impl Told {
    fn answering(self, errors: impl IntoIterator<Item = LinkError>) -> Self {
        locked(&self.answers).extend(errors);
        self
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *locked(&self.heard)).into_iter().map(|(session, _)| session).collect()
    }
}

fn host_refused(code: &str, public: &str) -> LinkError {
    let detail = (!public.is_empty()).then(|| ErrorDetail { code: public.into(), ..Default::default() });
    LinkError::Refused(Box::new(HostError { code: code.into(), detail }))
}

fn no_of(session_id: &str) -> AgentCommand {
    AgentCommand::Mute { session_id: session_id.into(), screen: "example.editor".into(), target: BTreeMap::new() }
}

/// The loop of one connection, running until it is aborted, as a connection that ends drops it.
fn connection(host: &Told, noes: &Noes) -> JoinHandle<Infallible> {
    tokio::spawn(tell(host.clone(), noes.clone()))
}

fn updates() -> (Updates, Receiver<Update>) {
    let (queue, seen) = channel(8);
    (Updates::new(queue), seen)
}

#[tokio::test(start_paused = true)]
async fn a_no_said_with_no_connection_is_told_to_the_next_one_while_it_lasts() {
    let ((updates, _seen), noes, host) = (updates(), Noes::default(), Told::default());
    offline(&noes, &updates, no_of("old"));
    later(540).await;
    offline(&noes, &updates, no_of("new"));
    later(90).await;
    // Ten minutes after the first, only the second is worth telling.
    let first = connection(&host, &noes);
    later(1).await;
    assert_eq!(host.take(), ["new"]);
    // Heard: not told again, on this connection or the next.
    later(120).await;
    first.abort();
    let second = connection(&host, &noes);
    later(1).await;
    assert!(host.take().is_empty());
    second.abort();
}

#[tokio::test(start_paused = true)]
async fn a_no_that_fails_in_passing_is_tried_again_on_the_same_connection() {
    let failures = [
        LinkError::Unavailable,
        host_refused("internal", ""),
        host_refused("resource_exhausted", ""),
        host_refused("aborted", ""),
        // The public code of the detail does not decide: the host could not look just now.
        host_refused("unavailable", "not_found"),
    ];
    let ((updates, _seen), noes, host) = (updates(), Noes::default(), Told::default().answering(failures));
    let live = connection(&host, &noes);
    offline(&noes, &updates, no_of("s"));
    later(60).await;
    let heard: Vec<Instant> = locked(&host.heard).iter().map(|(_, at)| *at).collect();
    assert_eq!(heard.len(), 6, "five failures, then heard");
    let pauses: Vec<u128> = heard.windows(2).map(|pair| (pair[1] - pair[0]).as_millis()).collect();
    assert_eq!(pauses, [500, 1_000, 2_000, 4_000, 8_000]);
    // Heard: nothing is left to try.
    host.take();
    later(600).await;
    assert!(host.take().is_empty());
    live.abort();
}

#[tokio::test(start_paused = true)]
async fn a_no_that_keeps_failing_is_given_up_when_the_host_would_have_forgotten_it() {
    let failures = std::iter::repeat_with(|| LinkError::Unavailable).take(100);
    let ((updates, _seen), noes, host) = (updates(), Noes::default(), Told::default().answering(failures));
    let live = connection(&host, &noes);
    offline(&noes, &updates, no_of("s"));
    later(700).await;
    assert!((20..40).contains(&host.take().len()), "bounded by the pauses");
    later(700).await;
    assert!(host.take().is_empty());
    // Nothing waits now, and a new one is told at once.
    locked(&host.answers).clear();
    offline(&noes, &updates, no_of("next"));
    later(1).await;
    assert_eq!(host.take(), ["next"]);
    live.abort();
}

#[tokio::test(start_paused = true)]
async fn a_new_no_does_not_wait_out_the_pause_of_an_old_one() {
    let failures = std::iter::repeat_with(|| LinkError::Unavailable).take(100);
    let ((updates, _seen), noes, host) = (updates(), Noes::default(), Told::default().answering(failures));
    let live = connection(&host, &noes);
    offline(&noes, &updates, no_of("old"));
    // The pauses are at their longest by now, and the next try of the old one is more than a second away.
    later(300).await;
    host.take();
    offline(&noes, &updates, no_of("new"));
    later(1).await;
    assert_eq!(host.take(), ["old", "new", "old", "new"], "at once, and then after the short pauses again");
    live.abort();
}

#[tokio::test(start_paused = true)]
async fn a_no_the_host_refuses_is_dropped_and_the_noes_are_bounded() {
    let refusals = ["invalid_argument", "not_found", "permission_denied", "unimplemented"].map(|code| host_refused(code, ""));
    let ((updates, _seen), noes) = (updates(), Noes::default());
    let host = Told::default().answering(refusals);
    for n in 0..=MAX_NOES {
        offline(&noes, &updates, no_of(&n.to_string()));
    }
    let live = connection(&host, &noes);
    later(600).await;
    let heard = host.take();
    assert_eq!((heard.len(), heard.first().map(String::as_str)), (MAX_NOES, Some("1")), "the oldest made room, each was told once");
    live.abort();
}

#[tokio::test(start_paused = true)]
async fn a_read_with_no_connection_is_answered_as_a_failure() {
    let (queue, mut seen) = channel(8);
    let asked_in = ("host-1".to_owned(), 4);
    let get = AgentCommand::Get { owner: 3, workspace_id: "ws".into(), request_id: "req-9".into(), asked_in: asked_in.clone() };
    offline(&Noes::default(), &Updates::new(queue), get);
    let Ok(Update::Agent(AgentUpdate::Got { owner, request_id, asked_in: back, result })) = seen.try_recv() else {
        panic!("no answer");
    };
    assert_eq!((owner, request_id.as_str(), back), (3, "req-9", asked_in));
    assert_eq!(result.err().map(|failure| failure.code), Some("unavailable".to_owned()));
}
