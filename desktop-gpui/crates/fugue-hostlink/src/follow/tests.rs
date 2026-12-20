//! The followed set against a scripted host: the diff of a new set, the cap, the duplicates and empty ids, a
//! reconnect, and the topics that stop when a session is unfollowed. Time is paused.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::mpsc::{channel, Receiver};

use super::*;
use crate::error::LinkError;
use crate::pb::host::subscribe_response::Kind;
use crate::pb::host::{SnapshotEvent, StreamEnd, SubscribeResponse};
use crate::router::{Cursor, Router};
use crate::subscriptions::{Events, Source};

fn ids(of: &[&str]) -> Vec<String> {
    of.iter().map(|s| (*s).to_owned()).collect()
}

// ---- the plan ----

#[test]
fn a_new_set_adds_what_is_new_and_removes_what_is_gone() {
    let plan = plan(&ids(&["a", "b"]), ids(&["b", "c"])).unwrap_or_else(|_| panic!("within the cap"));
    assert_eq!((plan.add, plan.remove, plan.set), (ids(&["c"]), ids(&["a"]), ids(&["b", "c"])));
}

#[test]
fn a_reorder_changes_nothing_to_open_or_close() {
    let plan = plan(&ids(&["a", "b", "c"]), ids(&["c", "a", "b"])).unwrap_or_else(|_| panic!("within the cap"));
    assert!(plan.add.is_empty() && plan.remove.is_empty());
    assert_eq!(plan.set, ids(&["c", "a", "b"]));
}

#[test]
fn repeats_fold_into_the_first_and_empty_ids_are_ignored() {
    let plan = plan(&[], ids(&["a", "", "b", "a", "", "b"])).unwrap_or_else(|_| panic!("within the cap"));
    assert_eq!((plan.set, plan.add), (ids(&["a", "b"]), ids(&["a", "b"])));
}

#[test]
fn an_empty_request_unfollows_everything() {
    let plan = plan(&ids(&["a", "b"]), Vec::new()).unwrap_or_else(|_| panic!("within the cap"));
    assert_eq!((plan.set.len(), plan.remove), (0, ids(&["a", "b"])));
}

#[test]
fn the_cap_counts_distinct_sessions_and_a_set_over_it_is_refused_whole() {
    let six = ids(&["1", "2", "3", "4", "5", "6"]);
    assert!(plan(&[], six.clone()).is_ok());
    let mut padded = six.clone();
    padded.extend(ids(&["1", "", "2"]));
    assert!(plan(&[], padded).is_ok(), "repeats and empty ids do not count");
    let mut seven = six;
    seven.push("7".into());
    assert_eq!(plan(&ids(&["1"]), seven), Err(FollowRefused { requested: 7, max: MAX_FOLLOWED }));
}

// ---- over a connection ----

type Script = Result<Option<SubscribeResponse>, LinkError>;
/// A topic and the streams it will be given, one per subscribe.
type TopicScript = (String, VecDeque<Vec<Script>>);

fn snapshot(sequence: u64) -> SubscribeResponse {
    SubscribeResponse { kind: Some(Kind::Snapshot(SnapshotEvent { sequence, state: Vec::new(), incarnation_id: "inc".into() })) }
}

fn resync_demand() -> SubscribeResponse {
    SubscribeResponse { kind: Some(Kind::End(StreamEnd { resync_required: true })) }
}

#[derive(Clone, Debug)]
struct Open {
    topic: String,
    cursor: Option<Cursor>,
}

/// A host that records each subscribe and plays the next script of the topic; a stream whose script ran out stays open.
#[derive(Clone, Default)]
struct Fake {
    scripts: Arc<Mutex<Vec<TopicScript>>>,
    opens: Arc<Mutex<Vec<Open>>>,
}

impl Fake {
    fn script(self, topic: &str, streams: Vec<Vec<Script>>) -> Self {
        self.scripts.lock().unwrap_or_else(|e| e.into_inner()).push((topic.into(), streams.into()));
        self
    }

    fn opens(&self, topic: &str) -> Vec<Open> {
        self.opens.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|o| o.topic == topic).cloned().collect()
    }

    fn opened_topics(&self) -> Vec<String> {
        let mut topics: Vec<String> = self.opens.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|o| o.topic.clone()).collect();
        topics.sort();
        topics.dedup();
        topics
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
        self.opens.lock().unwrap_or_else(|e| e.into_inner()).push(Open { topic: topic.into(), cursor: cursor.cloned() });
        let mut scripts = self.scripts.lock().unwrap_or_else(|e| e.into_inner());
        let next = scripts.iter_mut().find(|(t, _)| t == topic).and_then(|(_, streams)| streams.pop_front());
        Ok(Scripted(next.unwrap_or_default().into()))
    }
}

fn link(fake: &Fake, router: &Router) -> (Subscriptions<Fake>, Updates, Receiver<Update>) {
    let (tx, rx) = channel(64);
    (Subscriptions::new(fake.clone(), router.clone(), || {}), Updates::new(tx), rx)
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(10)).await;
}

fn sessions_of(updates: &mut Receiver<Update>) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    while let Ok(update) = updates.try_recv() {
        if let Update::Live { session_id, live } = update {
            out.push((session_id, matches!(live, Live::Resync)));
        }
    }
    out
}

#[tokio::test(start_paused = true)]
async fn each_added_session_opens_its_two_topics_from_a_snapshot() {
    let fake = Fake::default();
    let (mut subs, updates, _rx) = link(&fake, &Router::default());
    let mut wanted = Vec::new();
    apply(&mut subs, &updates, &mut wanted, ids(&["a", "b"]));
    settle().await;
    assert_eq!(wanted, ids(&["a", "b"]));
    assert_eq!(fake.opened_topics(), ["transcript-delta:a", "transcript-delta:b", "transcript:a", "transcript:b"]);
    assert!(fake.opens("transcript:a")[0].cursor.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_session_that_stays_is_not_opened_again_and_one_added_starts_from_a_snapshot() {
    let fake = Fake::default().script("transcript:a", vec![vec![Ok(Some(snapshot(5)))]]);
    let router = Router::default();
    let (mut subs, updates, _rx) = link(&fake, &router);
    let mut wanted = Vec::new();
    apply(&mut subs, &updates, &mut wanted, ids(&["a"]));
    settle().await;
    assert!(router.cursor("transcript:a").is_some());
    apply(&mut subs, &updates, &mut wanted, ids(&["b", "a"]));
    settle().await;
    assert_eq!(fake.opens("transcript:a").len(), 1, "a reorder plus an add leaves `a` alone");
    assert_eq!(fake.opens("transcript:b").len(), 1);
    assert!(router.cursor("transcript:a").is_some(), "its cursor is kept");
}

#[tokio::test(start_paused = true)]
async fn an_unfollowed_session_closes_both_topics_and_forgets_their_cursors() {
    let fake = Fake::default().script("transcript:a", vec![vec![Ok(Some(snapshot(5)))]]);
    let router = Router::default();
    let (mut subs, updates, _rx) = link(&fake, &router);
    let mut wanted = Vec::new();
    apply(&mut subs, &updates, &mut wanted, ids(&["a", "b"]));
    settle().await;
    apply(&mut subs, &updates, &mut wanted, ids(&["b"]));
    assert_eq!(wanted, ids(&["b"]));
    assert_eq!(router.cursor("transcript:a"), None);
    let before = fake.opens("transcript:a").len() + fake.opens("transcript-delta:a").len();
    // Time passes beyond any backoff: a closed topic is not subscribed again.
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(fake.opens("transcript:a").len() + fake.opens("transcript-delta:a").len(), before);
    assert_eq!(fake.opens("transcript:b").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_set_over_the_cap_is_refused_and_the_followed_set_stays() {
    let fake = Fake::default();
    let (mut subs, updates, mut rx) = link(&fake, &Router::default());
    let mut wanted = Vec::new();
    apply(&mut subs, &updates, &mut wanted, ids(&["a"]));
    apply(&mut subs, &updates, &mut wanted, ids(&["a", "b", "c", "d", "e", "f", "g"]));
    settle().await;
    assert_eq!(wanted, ids(&["a"]));
    assert_eq!(fake.opened_topics(), ["transcript-delta:a", "transcript:a"]);
    assert!(matches!(rx.try_recv(), Ok(Update::FollowRefused(FollowRefused { requested: 7, max: 6 }))));
}

#[tokio::test(start_paused = true)]
async fn while_not_connected_the_latest_set_is_kept_and_a_refused_one_is_reported() {
    let (tx, mut rx) = channel(8);
    let updates = Updates::new(tx);
    let mut wanted = Vec::new();
    keep(&Router::default(), &mut wanted, &updates, ids(&["a"]));
    keep(&Router::default(), &mut wanted, &updates, ids(&["b", "", "b", "c"]));
    assert_eq!(wanted, ids(&["b", "c"]));
    keep(&Router::default(), &mut wanted, &updates, ids(&["1", "2", "3", "4", "5", "6", "7"]));
    assert_eq!(wanted, ids(&["b", "c"]));
    assert!(matches!(rx.try_recv(), Ok(Update::FollowRefused(_))));
}

#[tokio::test(start_paused = true)]
async fn a_reconnect_opens_every_followed_session_from_its_cursor_and_each_asks_for_its_resync() {
    let router = Router::default();
    let first = Fake::default()
        .script("transcript:a", vec![vec![Ok(Some(snapshot(10)))]])
        .script("transcript:b", vec![vec![Ok(Some(snapshot(20)))]]);
    let mut wanted = Vec::new();
    {
        let (mut subs, updates, _rx) = link(&first, &router);
        apply(&mut subs, &updates, &mut wanted, ids(&["a", "b"]));
        settle().await;
    } // the connection is lost: its tasks stop, the router and the set stay.
      // The new host cannot continue either cursor and says so on each topic.
    let second = Fake::default()
        .script("transcript:a", vec![vec![Ok(Some(resync_demand()))]])
        .script("transcript:b", vec![vec![Ok(Some(resync_demand()))]]);
    let (mut subs, updates, mut rx) = link(&second, &router);
    resume(&mut subs, &updates, &wanted);
    settle().await;
    assert_eq!(second.opens("transcript:a")[0].cursor.as_ref().map(|c| c.sequence), Some(10));
    assert_eq!(second.opens("transcript:b")[0].cursor.as_ref().map(|c| c.sequence), Some(20));
    let mut resyncs: Vec<String> = sessions_of(&mut rx).into_iter().filter(|(_, resync)| *resync).map(|(id, _)| id).collect();
    resyncs.sort();
    assert_eq!(resyncs, ids(&["a", "b"]));
}

#[tokio::test(start_paused = true)]
async fn a_set_changed_while_offline_starts_its_sessions_from_a_snapshot() {
    let router = Router::default();
    let first = Fake::default().script("transcript:a", vec![vec![Ok(Some(snapshot(10)))]]);
    let mut wanted = Vec::new();
    {
        let (mut subs, updates, _rx) = link(&first, &router);
        apply(&mut subs, &updates, &mut wanted, ids(&["a"]));
        settle().await;
    }
    assert!(router.cursor("transcript:a").is_some());
    let (tx, _rx) = channel(8);
    let updates = Updates::new(tx);
    keep(&router, &mut wanted, &updates, Vec::new());
    keep(&router, &mut wanted, &updates, ids(&["a"]));
    assert_eq!(router.cursor("transcript:a"), None, "the old cursor does not resume a view that was emptied");
    let second = Fake::default();
    let (mut subs, updates, _rx) = link(&second, &router);
    resume(&mut subs, &updates, &wanted);
    settle().await;
    assert!(second.opens("transcript:a")[0].cursor.is_none());
}
