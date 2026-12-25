//! The live views: paced, latest wins, redacted before the cut, dropped on completion.

use std::borrow::Cow;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};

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

fn coalescer() -> (DeltaCoalescer, Arc<Sink>, Supervisor) {
    let supervisor = Supervisor::new(&CancellationToken::new(), NonZeroUsize::MIN, |_, _| {});
    let sink = Arc::new(Sink::default());
    let deltas = DeltaCoalescer::new(&supervisor, sink.clone(), Arc::new(Mask)).unwrap();
    (deltas, sink, supervisor)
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
