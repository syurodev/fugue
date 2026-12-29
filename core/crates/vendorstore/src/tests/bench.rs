//! What appends cost on a disk: bytes written, commits and latency, over the production schema and
//! migrations. It records and asserts no limit, and is run by hand:
//!
//! `cargo test --release -p fugue-vendorstore -- --ignored --nocapture --test-threads=1 measure_store_writes`
//!
//! The mix is what one owner's data held in December: envelopes of about 2 KB and 0.6 transcript
//! items an event, so each event here seals one body of 2 KB on average, as item content in three
//! of five and as the event's payload in the others.
//!
//! `FUGUE_BENCH_PRAGMAS` (as `journal_mode=WAL;synchronous=NORMAL;wal_autocheckpoint=1000`) is set
//! on the open store of this harness only. `FUGUE_BENCH_DIR` names the directory for the scratch
//! databases, by default `core/target/store-bench`; on a memory file system no byte counts.
//!
//! The numbers belong to the disk and the file system they were taken on, and a shared virtual
//! disk adds its own noise: compare only a before and an after on one machine.

use std::fs::{self, File};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use fugue_platform::redact::Secret;
use fugue_storage::DB_FILE_NAME;

use super::*;
use crate::VendorStore;

const RUNS: usize = 7;
/// Events of one run, over all its sessions.
const EVENTS: usize = 400;

struct Scenario {
    name: &'static str,
    sessions: usize,
    /// The sizes of the appends, taken in turn.
    batches: &'static [usize],
}

const SCENARIOS: [Scenario; 4] = [
    Scenario { name: "one session, one event an append", sessions: 1, batches: &[1] },
    Scenario { name: "four sessions at once, one event an append", sessions: 4, batches: &[1] },
    Scenario { name: "one session, batches of 5", sessions: 1, batches: &[5] },
    Scenario { name: "one session, bursts of 1 to 5", sessions: 1, batches: &[1, 3, 5, 2, 4] },
];

struct Run {
    /// None where the system does not count them.
    bytes_per_event: Option<f64>,
    commits_per_event: f64,
    p50_us: f64,
    p95_us: f64,
}

/// The `n`th event of a session.
fn mixed(n: usize) -> Event {
    // 2 KiB on average over five.
    let size = [512, 1024, 2048, 2560, 4096][(n / 5 + n) % 5];
    let body = vec![b'x'; size];
    if n % 5 >= 3 {
        return sealed(&body);
    }
    let mut event = item(&format!("item-{n}"), "assistant_message", ItemMetadata::default());
    if let Some(item) = event.item.as_mut() {
        item.content = Some(Secret::new(body));
    }
    event
}

/// The bytes this process has had written to storage.
fn written_bytes() -> Option<u64> {
    let io = fs::read_to_string("/proc/self/io").ok()?;
    io.lines().find_map(|line| line.strip_prefix("write_bytes: "))?.trim().parse().ok()
}

fn scratch() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let base = std::env::var_os("FUGUE_BENCH_DIR")
        .map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/store-bench"), PathBuf::from);
    let dir = base.join(format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&dir);
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).unwrap();
    dir
}

/// Makes everything written so far reach the disk, the log of a `WAL` journal included.
async fn settle(fixture: &Fixture, dir: &Path) {
    assert!(fixture.execute("PRAGMA wal_checkpoint(TRUNCATE)").await);
    File::open(dir.join(DB_FILE_NAME)).unwrap().sync_all().unwrap();
    File::open(dir).unwrap().sync_all().unwrap();
}

/// Appends `events` events to `session` and returns how long each append took, in microseconds.
async fn feed(vendor: Arc<VendorStore>, session: String, events: usize, batches: &'static [usize]) -> Vec<f64> {
    let (mut done, mut took) = (0, Vec::new());
    for size in batches.iter().cycle() {
        if done == events {
            break;
        }
        let size = (*size).min(events - done);
        let batch: Vec<Event> = (done..done + size).map(mixed).collect();
        // The session was created at sequence 0, and only this task appends to it.
        let expected = i64::try_from(done).unwrap();
        let started = Instant::now();
        vendor.append_batch(&session, expected, batch).await.unwrap();
        took.push(started.elapsed().as_secs_f64() * 1e6);
        done += size;
    }
    took
}

/// The nearest-rank percentile of `sorted`.
fn percentile(sorted: &[f64], percent: usize) -> f64 {
    sorted[(sorted.len() * percent).div_ceil(100).max(1) - 1]
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

async fn run(scenario: &Scenario, pragmas: &str) -> Run {
    let dir = scratch();
    let fixture = open(&dir, Config::default()).await;
    for statement in pragmas.split(';').map(str::trim).filter(|statement| !statement.is_empty()) {
        let statement: &'static str = Box::leak(format!("PRAGMA {statement}").into_boxed_str());
        assert!(fixture.execute(statement).await, "{statement}");
    }
    let sessions: Vec<String> = (0..scenario.sessions).map(|at| format!("s{at}")).collect();
    for session in &sessions {
        fixture.session(session).await;
    }
    settle(&fixture, &dir).await;
    let (bytes, commits) = (written_bytes(), fixture.vendor.context.probe.commits());

    let each = EVENTS / scenario.sessions;
    let feeds: Vec<_> =
        sessions.into_iter().map(|session| tokio::spawn(feed(Arc::clone(&fixture.vendor), session, each, scenario.batches))).collect();
    let mut took = Vec::new();
    for fed in feeds {
        took.extend(fed.await.unwrap());
    }
    let commits = fixture.vendor.context.probe.commits() - commits;
    settle(&fixture, &dir).await;
    let events = (each * scenario.sessions) as f64;
    let bytes_per_event = bytes.zip(written_bytes()).map(|(before, after)| (after - before) as f64 / events);

    fixture.shutdown().await;
    fs::remove_dir_all(&dir).unwrap();
    took.sort_by(f64::total_cmp);
    Run { bytes_per_event, commits_per_event: commits as f64 / events, p50_us: percentile(&took, 50), p95_us: percentile(&took, 95) }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, run by hand"]
async fn measure_store_writes() {
    let pragmas = std::env::var("FUGUE_BENCH_PRAGMAS").unwrap_or_default();
    let shown = if pragmas.is_empty() { "as production" } else { &pragmas };
    println!("pragmas: {shown}; {RUNS} runs of {EVENTS} events, medians");
    for scenario in &SCENARIOS {
        let mut runs = Vec::new();
        for _ in 0..RUNS {
            runs.push(run(scenario, &pragmas).await);
        }
        let of = |pick: fn(&Run) -> f64| median(runs.iter().map(pick).collect());
        let bytes: Vec<f64> = runs.iter().filter_map(|run| run.bytes_per_event).collect();
        let bytes = if bytes.len() == RUNS { format!("{:.0}", median(bytes)) } else { "skipped (no /proc/self/io)".to_owned() };
        println!(
            "{}: bytes/event={bytes} commits/event={:.3} append p50={:.0}us p95={:.0}us",
            scenario.name,
            of(|run| run.commits_per_event),
            of(|run| run.p50_us),
            of(|run| run.p95_us),
        );
    }
}

/// The hand-made percentile and median, which the numbers rest on.
#[test]
fn a_percentile_is_the_nearest_rank() {
    let values: Vec<f64> = (1..=20).map(f64::from).collect();
    assert_eq!((percentile(&values, 50), percentile(&values, 95), percentile(&values[..1], 95)), (10.0, 19.0, 1.0));
    assert_eq!(median(vec![3.0, 1.0, 2.0]), 2.0);
}
