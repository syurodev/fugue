//! A busy session replayed at a host's pace with the fake vendor, to see what the log gets. Run by
//! hand: `cargo test -p fugue-hostd -- --ignored --nocapture busy_session`.

use std::collections::BTreeMap;
use std::time::Instant;

use fugue_transcript::Kind;
use fugue_vendor_contract::{Observation, Partial};

use super::group::started;
use super::*;

const TURNS: usize = 20;
/// Live text frames of a turn, one every 20 ms.
const FRAMES: usize = 100;

/// The message without what differs between two lines of one kind.
fn kind(line: &str) -> String {
    let message = line.split_once(" msg=").map_or(line, |(_, message)| message);
    message.split(' ').take_while(|word| !word.contains('=')).collect::<Vec<_>>().join(" ")
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, run by hand"]
async fn measure_the_log_of_a_busy_session() {
    let host = Host::start().await;
    let session = host.session().await;
    let begun = Instant::now();
    for turn in 1..=TURNS {
        host.send(&format!("send-{turn}"), &session, "do it").await.unwrap();
        for frame in 0..FRAMES {
            let partial = Partial { item_id: format!("text-{turn}"), kind: Kind::AssistantMessage, text: Arc::new("more ".to_owned()) };
            host.vendor.emit(Observation { partial: Some(partial), ..Default::default() });
            if frame % 10 == 0 {
                host.vendor.emit(started(&session, &format!("tool-{turn}-{frame}")));
                let line = "vendor frame not shown kind=user origin=none flags=***".to_owned();
                host.vendor.emit(Observation { diagnostics: vec![line], ..Default::default() });
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        host.vendor.emit(completed(&format!("turn-{turn}")));
        while host.state(&session).await == "running" {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    let seconds = begun.elapsed().as_secs_f64();
    let (mut lines, mut kinds) = (0, BTreeMap::<String, usize>::new());
    for line in host.log().lines() {
        lines += 1;
        *kinds.entry(kind(line)).or_default() += 1;
    }
    // One line is one write: the logger gathers none.
    println!(
        "seconds={seconds:.1} turns={TURNS} frames={} lines={lines} lines_per_turn={:.1} lines_per_s={:.1}",
        TURNS * FRAMES,
        lines as f64 / TURNS as f64,
        lines as f64 / seconds
    );
    for (kind, n) in kinds {
        println!("{n:6} {kind}");
    }
}
