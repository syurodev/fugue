//! The router and the subscription loop against a scripted host: cursors, resume across a reconnect,
//! per-topic resync and the stop codes. Time is paused, so the backoff is exact and instant.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::time::Instant;

use super::*;
use crate::error::HostError;
use crate::pb::host::subscribe_response::Kind;
use crate::pb::host::{HostEvent, SnapshotEvent, StreamEnd};

type Script = Result<Option<SubscribeResponse>, LinkError>;
/// A topic and the streams it will be given, one per subscribe.
type TopicScript = (String, VecDeque<Vec<Script>>);

fn snapshot(sequence: u64) -> SubscribeResponse {
    SubscribeResponse { kind: Some(Kind::Snapshot(SnapshotEvent { sequence, state: Vec::new(), incarnation_id: "inc".into() })) }
}

fn event(sequence: u64) -> SubscribeResponse {
    SubscribeResponse { kind: Some(Kind::Event(HostEvent { sequence, r#type: "x".into(), payload: Vec::new() })) }
}

fn refused(code: &str) -> LinkError {
    LinkError::Refused(Box::new(HostError { code: code.into(), detail: None }))
}

/// One recorded subscribe: the topic, the cursor it carried and when.
#[derive(Clone, Debug)]
struct Open {
    topic: String,
    cursor: Option<Cursor>,
    at: Instant,
}

/// Each `open` takes the next script for its topic; a script is the messages of one stream, and a stream
/// whose script ran out stays open and quiet, as a live topic does.
#[derive(Clone, Default)]
struct Fake {
    scripts: Arc<Mutex<Vec<TopicScript>>>,
    opens: Arc<Mutex<Vec<Open>>>,
    /// Errors the next opens fail with, before any script is used.
    open_errors: Arc<Mutex<VecDeque<LinkError>>>,
}

impl Fake {
    fn script(self, topic: &str, streams: Vec<Vec<Script>>) -> Self {
        self.scripts.lock().unwrap_or_else(|e| e.into_inner()).push((topic.into(), streams.into()));
        self
    }

    fn opens(&self, topic: &str) -> Vec<Open> {
        self.opens.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|o| o.topic == topic).cloned().collect()
    }
}

struct Scripted(VecDeque<Script>);

impl Events for Scripted {
    async fn next(&mut self) -> Script {
        match self.0.pop_front() {
            Some(step) => step,
            None => std::future::pending().await,
        }
    }
}

impl Source for Fake {
    type Events = Scripted;
    async fn open(&self, topic: &str, cursor: Option<&Cursor>) -> Result<Scripted, LinkError> {
        self.opens.lock().unwrap_or_else(|e| e.into_inner()).push(Open {
            topic: topic.into(),
            cursor: cursor.cloned(),
            at: Instant::now(),
        });
        if let Some(err) = self.open_errors.lock().unwrap_or_else(|e| e.into_inner()).pop_front() {
            return Err(err);
        }
        let mut scripts = self.scripts.lock().unwrap_or_else(|e| e.into_inner());
        let next = scripts.iter_mut().find(|(t, _)| t == topic).and_then(|(_, streams)| streams.pop_front());
        Ok(Scripted(next.unwrap_or_default().into()))
    }
}

/// A handler that reports each sequence it sees, and each resync, on a channel.
fn recording(flow: impl Fn(u64) -> Flow + Send + 'static) -> (Handler, UnboundedReceiver<String>) {
    let (tx, rx): (UnboundedSender<String>, _) = unbounded_channel();
    let resync_tx = tx.clone();
    let on_message = move |message: SubscribeResponse| {
        let sequence = match message.kind {
            Some(Kind::Snapshot(s)) => s.sequence,
            Some(Kind::Event(e)) => e.sequence,
            _ => 0,
        };
        let _ = tx.send(format!("seen {sequence}"));
        flow(sequence)
    };
    (Handler::new(on_message, move || drop(resync_tx.send("resync".into()))), rx)
}

async fn take(rx: &mut UnboundedReceiver<String>, n: usize) -> Vec<String> {
    let mut out = Vec::new();
    for _ in 0..n {
        out.push(rx.recv().await.unwrap_or_default());
    }
    out
}

fn no_loss() -> impl Fn() + Send + Sync + 'static {
    || {}
}

#[tokio::test(start_paused = true)]
async fn a_stream_that_ends_is_resumed_after_the_last_sequence_seen() {
    let fake = Fake::default().script("quota", vec![vec![Ok(Some(snapshot(5))), Ok(Some(event(6))), Ok(None)], vec![Ok(Some(event(7)))]]);
    let mut subs = Subscriptions::new(fake.clone(), Router::default(), no_loss());
    let (handler, mut rx) = recording(|_| Flow::Continue);
    subs.add("quota", handler);
    assert_eq!(take(&mut rx, 3).await, ["seen 5", "seen 6", "seen 7"]);
    let opens = fake.opens("quota");
    assert_eq!(opens[0].cursor, None);
    assert_eq!(opens[1].cursor, Some(Cursor { incarnation_id: "inc".into(), sequence: 6 }));
}

#[tokio::test(start_paused = true)]
async fn the_cursors_survive_a_new_connection_and_each_topic_resumes_from_its_own() {
    let router = Router::default();
    let fake = Fake::default()
        .script("transcript:a", vec![vec![Ok(Some(snapshot(10)))], vec![]])
        .script("quota", vec![vec![Ok(Some(snapshot(3))), Ok(Some(event(4)))], vec![]]);
    let (a, mut rx_a) = recording(|_| Flow::Continue);
    let (q, mut rx_q) = recording(|_| Flow::Continue);
    {
        let mut first = Subscriptions::new(fake.clone(), router.clone(), no_loss());
        first.add("transcript:a", a);
        first.add("quota", q);
        take(&mut rx_a, 1).await;
        take(&mut rx_q, 2).await;
    } // the connection is gone: its tasks stop, the router stays.
    let mut second = Subscriptions::new(fake.clone(), router, no_loss());
    second.add("transcript:a", recording(|_| Flow::Continue).0);
    second.add("quota", recording(|_| Flow::Continue).0);
    tokio::time::sleep(Duration::from_millis(1)).await;
    assert_eq!(fake.opens("transcript:a")[1].cursor.as_ref().map(|c| c.sequence), Some(10));
    assert_eq!(fake.opens("quota")[1].cursor.as_ref().map(|c| c.sequence), Some(4));
}

#[tokio::test(start_paused = true)]
async fn a_dropped_item_resyncs_its_topic_only() {
    let fake = Fake::default()
        .script("transcript:a", vec![vec![Ok(Some(snapshot(1))), Ok(Some(event(2)))], vec![Ok(Some(snapshot(9)))]])
        .script("transcript:b", vec![vec![Ok(Some(snapshot(1))), Ok(Some(event(2))), Ok(None)]]);
    let router = Router::default();
    let mut subs = Subscriptions::new(fake.clone(), router.clone(), no_loss());
    // The queue refuses the item with sequence 2 on topic a.
    let (a, mut rx_a) = recording(|seq| if seq == 2 { Flow::Resync } else { Flow::Continue });
    let (b, mut rx_b) = recording(|_| Flow::Continue);
    subs.add("transcript:a", a);
    subs.add("transcript:b", b);
    assert_eq!(take(&mut rx_a, 4).await, ["seen 1", "seen 2", "resync", "seen 9"]);
    assert_eq!(take(&mut rx_b, 2).await, ["seen 1", "seen 2"]);
    // a read again from its snapshot, b from its cursor.
    assert_eq!(fake.opens("transcript:a")[1].cursor, None);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(fake.opens("transcript:b")[1].cursor.as_ref().map(|c| c.sequence), Some(2));
}

#[tokio::test(start_paused = true)]
async fn a_host_demand_to_resync_drops_the_cursor_and_asks_for_the_resync_read() {
    let ask = SubscribeResponse { kind: Some(Kind::End(StreamEnd { resync_required: true })) };
    let fake = Fake::default().script("transcript:a", vec![vec![Ok(Some(snapshot(4))), Ok(Some(ask))], vec![Ok(Some(snapshot(8)))]]);
    let mut subs = Subscriptions::new(fake.clone(), Router::default(), no_loss());
    let (handler, mut rx) = recording(|_| Flow::Continue);
    subs.add("transcript:a", handler);
    assert_eq!(take(&mut rx, 4).await, ["seen 4", "seen 0", "resync", "seen 8"]);
    assert_eq!(fake.opens("transcript:a")[1].cursor, None);
}

#[tokio::test(start_paused = true)]
async fn removing_a_topic_forgets_its_cursor() {
    let router = Router::default();
    let fake = Fake::default().script("transcript:a", vec![vec![Ok(Some(snapshot(4)))], vec![]]);
    let mut subs = Subscriptions::new(fake.clone(), router.clone(), no_loss());
    let (handler, mut rx) = recording(|_| Flow::Continue);
    subs.add("transcript:a", handler);
    take(&mut rx, 1).await;
    assert!(router.cursor("transcript:a").is_some());
    subs.remove("transcript:a");
    assert_eq!(router.cursor("transcript:a"), None);
    subs.add("transcript:a", recording(|_| Flow::Continue).0);
    tokio::time::sleep(Duration::from_millis(1)).await;
    assert_eq!(fake.opens("transcript:a")[1].cursor, None);
}

#[tokio::test(start_paused = true)]
async fn the_backoff_doubles_to_thirty_seconds_and_a_message_starts_it_over() {
    // Eight streams that end with nothing, then one with a message, then another that ends empty.
    let mut streams: Vec<Vec<Script>> = (0..8).map(|_| vec![Ok(None)]).collect();
    streams.push(vec![Ok(Some(event(1))), Ok(None)]);
    streams.push(vec![Ok(None)]);
    let fake = Fake::default().script("login", streams);
    let mut subs = Subscriptions::new(fake.clone(), Router::default(), no_loss());
    let (handler, mut rx) = recording(|_| Flow::Continue);
    subs.add("login", handler);
    take(&mut rx, 1).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let opens = fake.opens("login");
    let gaps: Vec<_> = opens.windows(2).map(|w| w[1].at - w[0].at).collect();
    let ms = Duration::from_millis;
    assert_eq!(gaps[..7], [ms(500), ms(1000), ms(2000), ms(4000), ms(8000), ms(16000), ms(30000)]);
    assert_eq!(gaps[7], ms(30000));
    // The message at the ninth open reset the backoff: the next gap is the first again.
    assert_eq!(gaps[8], ms(500));
}

#[tokio::test(start_paused = true)]
async fn not_found_and_permission_denied_stop_the_topic_for_good() {
    for code in ["not_found", "permission_denied"] {
        let fake = Fake::default().script("team:x", vec![vec![Err(refused(code))]]);
        let mut subs = Subscriptions::new(fake.clone(), Router::default(), no_loss());
        subs.add("team:x", recording(|_| Flow::Continue).0);
        tokio::time::sleep(Duration::from_secs(120)).await;
        assert_eq!(fake.opens("team:x").len(), 1, "{code}");
    }
}

#[tokio::test(start_paused = true)]
async fn another_refusal_is_retried_and_a_lost_connection_is_reported_once() {
    let fake = Fake::default().script("vault", vec![vec![Err(refused("internal"))], vec![Err(LinkError::Unavailable)]]);
    let lost = Arc::new(Mutex::new(0));
    let count = lost.clone();
    let mut subs = Subscriptions::new(fake.clone(), Router::default(), move || *count.lock().unwrap_or_else(|e| e.into_inner()) += 1);
    subs.add("vault", recording(|_| Flow::Continue).0);
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(fake.opens("vault").len(), 2);
    assert_eq!(*lost.lock().unwrap_or_else(|e| e.into_inner()), 1);
}

#[tokio::test(start_paused = true)]
async fn a_stop_from_the_consumer_ends_the_topic() {
    let fake = Fake::default().script("quota", vec![vec![Ok(Some(snapshot(1))), Ok(None)]]);
    let mut subs = Subscriptions::new(fake.clone(), Router::default(), no_loss());
    subs.add("quota", recording(|_| Flow::Stop).0);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(fake.opens("quota").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_host_that_keeps_demanding_a_resync_is_backed_off_not_hammered() {
    let ask = || SubscribeResponse { kind: Some(Kind::End(StreamEnd { resync_required: true })) };
    let streams: Vec<Vec<Script>> = (0..6).map(|_| vec![Ok(Some(ask()))]).collect();
    let fake = Fake::default().script("transcript:a", streams);
    let mut subs = Subscriptions::new(fake.clone(), Router::default(), no_loss());
    let (handler, mut rx) = recording(|_| Flow::Continue);
    subs.add("transcript:a", handler);
    take(&mut rx, 12).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let opens = fake.opens("transcript:a");
    let gaps: Vec<_> = opens.windows(2).map(|w| w[1].at - w[0].at).collect();
    let ms = Duration::from_millis;
    assert_eq!(gaps[..5], [ms(500), ms(1000), ms(2000), ms(4000), ms(8000)]);
}

#[tokio::test(start_paused = true)]
async fn a_subscribe_too_large_to_send_drops_the_cursor_before_it_waits() {
    let router = Router::default();
    router.observe("t", &snapshot(7));
    let fake = Fake::default();
    fake.open_errors.lock().unwrap_or_else(|e| e.into_inner()).push_back(LinkError::RequestTooLarge("p".into()));
    let mut subs = Subscriptions::new(fake.clone(), router.clone(), no_loss());
    subs.add("t", recording(|_| Flow::Continue).0);
    tokio::time::sleep(Duration::from_millis(600)).await;
    let opens = fake.opens("t");
    assert!(opens[0].cursor.is_some(), "the first subscribe carried the cursor");
    assert_eq!(opens[1].cursor, None, "the retry starts from a snapshot");
    assert_eq!(router.cursor("t"), None);
}
