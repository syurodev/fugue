use std::time::{Duration, UNIX_EPOCH};

use fugue_interaction::{vendor_operation_key, Binding, Kind, Outcome, Spec};
use fugue_platform::clock::FakeClock;
use fugue_platform::ids::Sequence;
use tokio::sync::mpsc;

use super::*;

fn spec(at: std::time::SystemTime) -> Spec {
    Spec {
        operation_id: vendor_operation_key("s1", "t1", "r1").unwrap(),
        kind: Kind::Question,
        summary: "Which?".to_owned(),
        detail: String::new(),
        risk: String::new(),
        grant_scope_label: String::new(),
        relayed: true,
        offers: Vec::new(),
        options: Vec::new(),
        questions: vec![fugue_interaction::Question {
            id: "q1".to_owned(),
            question: "Which?".to_owned(),
            header: String::new(),
            options: Vec::new(),
            multi_select: false,
            secret: false,
        }],
        body: String::new(),
        expires_at: Some(at),
        binding: Binding {
            session_id: "s1".to_owned(),
            turn_id: "t1".to_owned(),
            vendor_request_id: "r1".to_owned(),
            ..Binding::default()
        },
    }
}

/// The clock of the test is paused: the runtime moves it to the timer only when nothing else can
/// run.
#[tokio::test(start_paused = true)]
async fn a_request_is_ended_at_its_deadline_and_the_timer_hears_of_a_new_one() {
    let start = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let clock = Arc::new(FakeClock::new(start));
    let changed = Arc::new(Notify::new());
    let (ended, mut ends) = mpsc::unbounded_channel();
    let wake = Arc::clone(&changed);
    let owner = Arc::new(Owner::new(Config {
        clock: Arc::clone(&clock) as Arc<dyn Clock>,
        uptime: Box::new(|| Duration::from_secs(1)),
        ids: Arc::new(Sequence::new("request")),
        incarnation: "boot".to_owned(),
        tags: None,
        vault_unlocked: Box::new(|| true),
        events: Box::new(move |event| {
            if let Event::Resolved(end) = event {
                ended.send(end.outcome).unwrap();
            }
            wake.notify_one();
        }),
    }));
    let stop = CancellationToken::new();
    let timer = tokio::spawn(expire(Arc::clone(&owner), changed, stop.clone()));
    // The timer is asleep with nothing to wait for.
    tokio::task::yield_now().await;
    owner.ensure(spec(start + Duration::from_secs(60))).unwrap();
    tokio::task::yield_now().await;
    clock.advance(Duration::from_secs(61));
    assert_eq!(ends.recv().await, Some(Outcome::Expired));
    assert!(owner.pending().is_empty());
    stop.cancel();
    timer.await.unwrap();
}
