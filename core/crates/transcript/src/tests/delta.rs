//! The live views: paced, latest wins, redacted before the cut, dropped on completion.

use std::borrow::Cow;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};

use fugue_platform::errcode::Code;
use fugue_platform::supervise::Supervisor;
use tokio::sync::Notify;
use tokio::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

use crate::delta::{Delta, DeltaCoalescer, DeltaSink};
use crate::item::Kind;
use crate::view::{Redactor, ViewKind};

struct Mask;

impl Redactor for Mask {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        text.replace("cross-secret", "[masked]").into()
    }
}

#[derive(Default)]
struct Sink {
    events: Mutex<Vec<(Delta, Instant)>>,
    published: Notify,
}

impl DeltaSink for Sink {
    fn publish(&self, delta: Delta) {
        self.events.lock().unwrap().push((delta, Instant::now()));
        self.published.notify_one();
    }
}

impl Sink {
    /// Waits for the paused clock to carry the publisher to `count` views.
    async fn wait(&self, count: usize) {
        while self.events.lock().unwrap().len() < count {
            self.published.notified().await;
        }
    }

    fn read<T>(&self, read: impl FnOnce(&[(Delta, Instant)]) -> T) -> T {
        read(&self.events.lock().unwrap())
    }
}

fn coalescer_under(parent: &CancellationToken, sink: Arc<dyn DeltaSink>) -> (DeltaCoalescer, Supervisor) {
    let supervisor = Supervisor::new(parent, NonZeroUsize::MIN, |_, _| {});
    let deltas = DeltaCoalescer::new(&supervisor, sink, Arc::new(Mask)).unwrap();
    (deltas, supervisor)
}

fn coalescer() -> (DeltaCoalescer, Arc<Sink>, Supervisor) {
    let sink = Arc::new(Sink::default());
    let (deltas, supervisor) = coalescer_under(&CancellationToken::new(), sink.clone());
    (deltas, sink, supervisor)
}

/// Lets five seconds of the paused clock pass, a publishing period at a time.
async fn pass_five_seconds() {
    for _ in 0..150 {
        tokio::time::advance(Duration::from_millis(34)).await;
    }
}

fn say_many(deltas: &DeltaCoalescer, count: usize) {
    for i in 0..count {
        say(deltas, &i.to_string(), 0, Kind::AssistantMessage, "value");
    }
}

fn published(sink: &Sink) -> usize {
    sink.read(<[_]>::len)
}

fn say(deltas: &DeltaCoalescer, id: &str, base: u64, kind: Kind, text: &str) {
    deltas.update(id, base, ViewKind::Text, kind, text.to_string());
}

#[tokio::test(start_paused = true)]
async fn publishes_at_most_thirty_views_a_second_and_the_latest() {
    let (deltas, sink, _supervisor) = coalescer();
    say(&deltas, "one", 0, Kind::AssistantMessage, "first");
    sink.wait(1).await;
    say(&deltas, "one", 0, Kind::AssistantMessage, "old");
    say(&deltas, "one", 0, Kind::Reasoning, "latest");
    sink.wait(2).await;
    sink.read(|events| assert!(events[1].0.view.text == "latest" && events[1].0.kind == Kind::Reasoning));
    for i in 0..31 {
        say(&deltas, &i.to_string(), 0, Kind::AssistantMessage, "value");
    }
    sink.wait(33).await;
    sink.read(|events| assert!(events[30].1 - events[0].1 >= Duration::from_secs(1)));
    deltas.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn redacts_before_the_cut_and_flushes_on_close() {
    let (deltas, sink, _supervisor) = coalescer();
    let lead = "x".repeat(65_530);
    say(&deltas, "one", 0, Kind::AssistantMessage, &format!("{lead}cross-"));
    sink.wait(1).await;
    say(&deltas, "one", 0, Kind::AssistantMessage, &format!("{lead}cross-secret"));
    deltas.close().await.unwrap();
    sink.read(|events| {
        assert_eq!(events.len(), 2);
        assert!(events[0].0.view.text.contains("cross-"));
        assert!(!events[1].0.view.text.contains("cross-") && events[1].0.view.text.contains("[maske"));
    });
    say(&deltas, "late", 0, Kind::AssistantMessage, "after close");
    deltas.close().await.unwrap();
    sink.read(|events| assert_eq!(events.len(), 2));
}

#[tokio::test(start_paused = true)]
async fn completion_drops_the_pending_and_the_stale_view() {
    let (deltas, sink, _supervisor) = coalescer();
    say(&deltas, "other", 0, Kind::AssistantMessage, "first");
    sink.wait(1).await;
    say(&deltas, "one", 0, Kind::AssistantMessage, "pending");
    deltas.complete("one", 1);
    say(&deltas, "one", 0, Kind::AssistantMessage, "stale");
    say(&deltas, "marker", 0, Kind::AssistantMessage, "marker");
    sink.wait(2).await;
    sink.read(|events| assert!(events.len() == 2 && events[1].0.item_id == "marker"));
    say(&deltas, "one", 1, Kind::AssistantMessage, "fresh");
    sink.wait(3).await;
    sink.read(|events| assert!(events[2].0.base_revision == 1 && events[2].0.view.text == "fresh"));
    deltas.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn keeps_a_bounded_number_of_pending_items() {
    let (deltas, sink, _supervisor) = coalescer();
    for i in 0..1500 {
        say(&deltas, &i.to_string(), 0, Kind::AssistantMessage, "value");
    }
    deltas.close().await.unwrap();
    sink.read(|events| assert!(events.len() == 1024 && events[0].0.item_id == "476"));
}

#[tokio::test(start_paused = true)]
async fn a_close_that_was_given_up_on_can_be_repeated() {
    let (deltas, sink, _supervisor) = coalescer();
    say_many(&deltas, 30);
    assert!(tokio::time::timeout(Duration::from_millis(100), deltas.close()).await.is_err());
    deltas.close().await.unwrap();
    assert_eq!(published(&sink), 30);
}

#[tokio::test(start_paused = true)]
async fn a_drop_after_a_given_up_close_stops_publishing() {
    let (deltas, sink, _supervisor) = coalescer();
    say_many(&deltas, 300);
    assert!(tokio::time::timeout(Duration::from_millis(100), deltas.close()).await.is_err());
    drop(deltas);
    let at_drop = published(&sink);
    pass_five_seconds().await;
    assert!(at_drop < 10 && published(&sink) == at_drop, "{at_drop} then {}", published(&sink));
}

#[tokio::test(start_paused = true)]
async fn a_drop_without_a_close_stops_publishing() {
    let (deltas, sink, _supervisor) = coalescer();
    say_many(&deltas, 300);
    sink.wait(3).await;
    drop(deltas);
    let at_drop = published(&sink);
    pass_five_seconds().await;
    assert_eq!(published(&sink), at_drop);
}

#[tokio::test(start_paused = true)]
async fn every_close_of_a_stopped_publisher_fails() {
    let parent = CancellationToken::new();
    let (deltas, _supervisor) = coalescer_under(&parent, Arc::new(Sink::default()));
    parent.cancel();
    for _ in 0..2 {
        assert_eq!(deltas.close().await.unwrap_err().code(), Code::Canceled);
    }
}

struct Broken;

impl DeltaSink for Broken {
    fn publish(&self, _: Delta) {
        panic!("the sink is broken");
    }
}

#[tokio::test(start_paused = true)]
async fn every_close_of_a_panicked_publisher_fails() {
    let (deltas, _supervisor) = coalescer_under(&CancellationToken::new(), Arc::new(Broken));
    say_many(&deltas, 1);
    for _ in 0..2 {
        assert_eq!(deltas.close().await.unwrap_err().code(), Code::Internal);
    }
}

#[tokio::test(start_paused = true)]
async fn the_highest_completed_revision_counts() {
    let (deltas, sink, _supervisor) = coalescer();
    deltas.complete("one", 5);
    deltas.complete("one", 2);
    say(&deltas, "one", 3, Kind::AssistantMessage, "stale");
    say(&deltas, "marker", 0, Kind::AssistantMessage, "marker");
    deltas.close().await.unwrap();
    sink.read(|events| assert!(events.len() == 1 && events[0].0.item_id == "marker"));
}

#[tokio::test(start_paused = true)]
async fn an_item_completed_long_ago_still_refuses_a_stale_view() {
    let (deltas, sink, _supervisor) = coalescer();
    deltas.complete("first", 1);
    for i in 1..(1 << 16) {
        deltas.complete(&i.to_string(), 1);
    }
    say(&deltas, "first", 0, Kind::AssistantMessage, "stale");
    deltas.close().await.unwrap();
    assert_eq!(published(&sink), 0);
}

#[tokio::test(start_paused = true)]
async fn a_grown_text_is_published_whole_and_a_new_stream_replaces_it() {
    let (deltas, sink, _supervisor) = coalescer();
    let grow = |text: &str| deltas.grow("one", 0, ViewKind::Text, Kind::AssistantMessage, text);
    // No await between these, so each batch is one pending item.
    grow("h\u{e9}");
    grow("h\u{e9}llo");
    sink.wait(1).await;
    assert_eq!(sink.read(|events| events[0].0.view.text.clone()), "h\u{e9}llo");
    grow("h\u{e9}llo there");
    // Shorter, then the same length with another ending, then one cut inside a character.
    grow("over");
    grow("next");
    sink.wait(2).await;
    assert_eq!(sink.read(|events| events[1].0.view.text.clone()), "next");
    grow("abc");
    grow("ab\u{e9}");
    sink.wait(3).await;
    assert_eq!(sink.read(|events| events[2].0.view.text.clone()), "ab\u{e9}");
    // Another beginning under the same end is another stream.
    let end = "x".repeat(200);
    grow(&format!("a{end}"));
    grow(&format!("b{end}"));
    sink.wait(4).await;
    assert_eq!(sink.read(|events| events[3].0.view.text.clone()), format!("b{end}"));
}
