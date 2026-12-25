use std::sync::atomic::{AtomicU64, Ordering};

use futures::FutureExt;

use super::*;

fn hub_with_topic(ring_cap: usize) -> Arc<EventHub> {
    let hub = EventHub::new("inc".to_string());
    hub.register_ephemeral("t", ring_cap, || Ok(b"state".to_vec())).unwrap();
    hub
}

fn event(n: u64) -> Event {
    Event::new("e", n.to_string().into_bytes())
}

/// The events already queued, and whether the stream then ended asking for a resync.
fn drain(subscription: &mut Subscription) -> (Vec<u64>, Option<bool>) {
    let mut seqs = Vec::new();
    loop {
        match subscription.next().now_or_never() {
            Some(Some(event)) => seqs.push(event.seq),
            Some(None) => return (seqs, Some(subscription.resync_required())),
            None => return (seqs, None),
        }
    }
}

fn cursor(sequence: u64) -> Option<Cursor<'static>> {
    Some(Cursor { topic: "t", incarnation: "inc", sequence })
}

async fn refusal(hub: &Arc<EventHub>, topic: &str, cursor: Option<Cursor<'_>>) -> Code {
    hub.subscribe(topic, cursor).await.err().unwrap().code()
}

#[tokio::test]
async fn unknown_topics_foreign_cursors_and_a_draining_hub_are_refused() {
    let hub = hub_with_topic(4);
    assert_eq!(refusal(&hub, "nope", None).await, Code::PermissionDenied);
    assert_eq!(refusal(&hub, "", None).await, Code::PermissionDenied);
    // The topic is checked before the cursor.
    assert_eq!(refusal(&hub, "nope", cursor(0)).await, Code::PermissionDenied);
    let foreign = Cursor { topic: "other", incarnation: "inc", sequence: 0 };
    assert_eq!(refusal(&hub, "t", Some(foreign)).await, Code::InvalidArgument);
    assert_eq!(hub.subscribers("t"), 0);
    hub.end_streams();
    assert_eq!(refusal(&hub, "t", None).await, Code::Unavailable);
}

#[tokio::test]
async fn a_cursor_is_caught_up_from_the_ring_or_answered_with_a_snapshot() {
    let hub = hub_with_topic(2);
    for n in 1..=3 {
        hub.publish("t", event(n)).unwrap();
    }
    let mut caught_up = hub.subscribe("t", cursor(1)).await.unwrap();
    assert!(caught_up.take_snapshot().is_none());
    assert_eq!(drain(&mut caught_up), (vec![2, 3], None));
    // Older than the ring, ahead of the topic, and of another incarnation.
    let other = Some(Cursor { topic: "t", incarnation: "old", sequence: 3 });
    for stale in [cursor(0), cursor(9), other] {
        let mut subscription = hub.subscribe("t", stale).await.unwrap();
        assert_eq!(subscription.take_snapshot(), Some((b"state".to_vec(), 3)));
        assert_eq!(drain(&mut subscription), (vec![], None));
    }
}

#[tokio::test]
async fn a_full_queue_drops_deltas_coalesces_them_and_resyncs_for_anything_else() {
    let hub = hub_with_topic(4);
    let mut slow = hub.subscribe("t", None).await.unwrap();
    for n in 0..512 {
        hub.publish("t", event(n)).unwrap();
    }
    hub.publish("t", event(0).latest_for_key("a")).unwrap();
    hub.publish("t", event(0)).unwrap();
    hub.publish("t", event(0)).unwrap();
    let (seqs, end) = drain(&mut slow);
    assert_eq!((seqs.len(), seqs.last(), end), (512, Some(&512), Some(true)));

    let mut deltas = hub.subscribe("t", None).await.unwrap();
    for _ in 0..3 {
        hub.publish("t", event(0).latest_for_key("a")).unwrap();
    }
    hub.publish("t", event(0).latest_for_key("b")).unwrap();
    let base = deltas.take_snapshot().unwrap().1;
    assert_eq!(drain(&mut deltas), (vec![base + 3, base + 4], None));
}

#[tokio::test]
async fn the_bytes_a_subscriber_may_hold_are_bounded() {
    let hub = hub_with_topic(4);
    let mut slow = hub.subscribe("t", None).await.unwrap();
    let big: Arc<[u8]> = vec![0; 12 << 20].into();
    for _ in 0..3 {
        hub.publish("t", Event::new("e", Arc::clone(&big))).unwrap();
    }
    assert_eq!(drain(&mut slow), (vec![1, 2], Some(true)));
    // The ring keeps only what fits, so an old cursor gets a snapshot.
    assert!(hub.subscribe("t", cursor(1)).await.unwrap().take_snapshot().is_some());
    assert!(hub.subscribe("t", cursor(2)).await.unwrap().take_snapshot().is_none());
}

#[tokio::test]
async fn a_drain_ends_cleanly_after_what_was_queued_and_a_removed_topic_asks_for_a_resync() {
    let hub = hub_with_topic(4);
    let mut subscription = hub.subscribe("t", None).await.unwrap();
    hub.publish("t", event(1)).unwrap();
    hub.end_streams();
    hub.publish("t", event(2)).unwrap();
    assert_eq!(drain(&mut subscription), (vec![1], Some(false)));

    let hub = hub_with_topic(4);
    let mut subscription = hub.subscribe("t", None).await.unwrap();
    assert!(hub.unregister("t"));
    assert!(!hub.unregister("t"));
    assert_eq!(drain(&mut subscription), (vec![], Some(true)));
}

#[tokio::test]
async fn a_dropped_subscription_leaves_the_topic() {
    let hub = hub_with_topic(4);
    let subscription = hub.subscribe("t", None).await.unwrap();
    assert_eq!(hub.subscribers("t"), 1);
    drop(subscription);
    assert_eq!(hub.subscribers("t"), 0);
}

/// Durable: the sequence is the owner's, and what `since` returns is not repeated live.
struct Log {
    last: AtomicU64,
    keeps_from: u64,
}

impl DurableTopic for Log {
    fn snapshot(&self) -> BoxFuture<'_, Result<(Vec<u8>, u64), Error>> {
        Box::pin(async move { Ok((b"log".to_vec(), self.last.load(Ordering::Relaxed))) })
    }

    fn since(&self, seq: u64) -> BoxFuture<'_, Result<Option<Vec<Event>>, Error>> {
        Box::pin(async move {
            let last = self.last.load(Ordering::Relaxed);
            Ok((seq >= self.keeps_from).then(|| (seq + 1..=last).map(|n| event(n).at(n)).collect()))
        })
    }
}

#[tokio::test]
async fn a_durable_topic_catches_up_from_its_owner_without_repeating_an_event() {
    let hub = EventHub::new("inc".to_string());
    hub.register_durable("t", Arc::new(Log { last: AtomicU64::new(5), keeps_from: 2 })).unwrap();
    let old_incarnation = Some(Cursor { topic: "t", incarnation: "old", sequence: 3 });
    let mut resumed = hub.subscribe("t", old_incarnation).await.unwrap();
    assert!(resumed.take_snapshot().is_none());
    hub.publish("t", event(5).at(5)).unwrap();
    hub.publish_live("t", event(5).at(5));
    hub.publish("t", event(6).at(6)).unwrap();
    assert_eq!(drain(&mut resumed), (vec![4, 5, 5, 6], None));

    let mut purged = hub.subscribe("t", cursor(1)).await.unwrap();
    assert_eq!(purged.take_snapshot(), Some((b"log".to_vec(), 5)));
    // A publish that goes back means the subscribers have a gap.
    hub.publish("t", event(5).at(5)).unwrap();
    assert_eq!(drain(&mut purged), (vec![], Some(true)));
    assert!(hub.publish("t", event(7)).is_err(), "a durable event needs its sequence");
}
