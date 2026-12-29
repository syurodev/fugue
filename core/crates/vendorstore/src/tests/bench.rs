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
//! on the open store of this harness only, and read back. `FUGUE_BENCH_DIR` names the directory for the scratch
//! databases, by default `core/target/store-bench`; on a memory file system no byte counts.
//!
//! `bytes/event` is `write_bytes` of this process. It leaves out what the file system writes for its
//! own journal, which the `DELETE` journal mode causes more of than `WAL` (a file is made and
//! removed for each commit): it understates that difference. `device bytes/event` is what was written
//! to the whole device of the scratch directory, the file system's journal included and everything
//! else the machine wrote meanwhile: a noisy second figure, on Linux only.
//!
//! The numbers belong to the disk and the file system they were taken on, and a shared virtual
//! disk adds its own noise: compare only a before and an after on one machine.

use std::fs::{self, File};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use fugue_platform::redact::Secret;
use fugue_storage::rusqlite::types::Value;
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
    device_bytes_per_event: Option<f64>,
    /// What the connection said its journal settings are.
    settings: String,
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

/// The bytes written to the device that holds `dir`, by anyone.
fn device_bytes(dir: &Path) -> Option<u64> {
    let device = fs::metadata(dir).ok()?.dev();
    let major = ((device >> 8) & 0xfff) | ((device >> 32) & !0xfff);
    let minor = (device & 0xff) | ((device >> 12) & !0xff);
    let stat = fs::read_to_string(format!("/sys/dev/block/{major}:{minor}/stat")).ok()?;
    // The seventh number is the sectors written, of 512 bytes whatever the device's are.
    Some(stat.split_whitespace().nth(6)?.parse::<u64>().ok()? * 512)
}

/// What the connection says the setting is; empty for a name SQLite does not know.
async fn setting(fixture: &Fixture, name: String) -> String {
    let read = move |conn: &mut Connection| {
        Ok(match conn.query_row(&format!("PRAGMA {name}"), [], |row| row.get::<_, Value>(0)) {
            Ok(Value::Integer(number)) => number.to_string(),
            Ok(Value::Text(text)) => text,
            _ => String::new(),
        })
    };
    fixture.store.call(read).await.unwrap()
}

/// Whether `held`, as SQLite reads it back, is the `asked` value.
fn took_effect(name: &str, asked: &str, held: &str) -> bool {
    let levels = ["off", "normal", "full", "extra"];
    let level = levels.iter().position(|level| level.eq_ignore_ascii_case(asked));
    let level = level.filter(|_| name.eq_ignore_ascii_case("synchronous"));
    held.eq_ignore_ascii_case(&level.map_or_else(|| asked.to_owned(), |level| level.to_string()))
}

/// Sets the pragmas asked for, fails when one did not take, and returns the journal settings.
async fn configure(fixture: &Fixture, pragmas: &str) -> String {
    for asked in pragmas.split(';').map(str::trim).filter(|asked| !asked.is_empty()) {
        // One without a value does not read back as nothing, so it fails below.
        let (name, value) = asked.split_once('=').unwrap_or((asked, ""));
        let statement: &'static str = Box::leak(format!("PRAGMA {asked}").into_boxed_str());
        assert!(fixture.execute(statement).await, "{statement}");
        let held = setting(fixture, name.trim().to_owned()).await;
        assert!(took_effect(name.trim(), value.trim(), &held), "{asked} did not take: {held:?}");
    }
    let mut settings = Vec::new();
    for name in ["journal_mode", "synchronous", "wal_autocheckpoint"] {
        settings.push(format!("{name}={}", setting(fixture, name.to_owned()).await));
    }
    settings.join(" ")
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
    let (mut done, mut sequence, mut took) = (0, 2, Vec::new());
    for size in batches.iter().cycle() {
        if done == events {
            break;
        }
        let size = (*size).min(events - done);
        let batch: Vec<Event> = (done..done + size).map(mixed).collect();
        // The session was created at sequence 1 and its turn started, and only this task appends to it.
        let started = Instant::now();
        sequence = vendor.append_batch(&session, sequence, batch).await.unwrap();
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
    let settings = configure(&fixture, pragmas).await;
    let sessions: Vec<String> = (0..scenario.sessions).map(|at| format!("s{at}")).collect();
    for session in &sessions {
        fixture.session(session).await;
        // The items belong to it.
        fixture.vendor.append_batch(session, 1, vec![turn("t")]).await.unwrap();
    }
    settle(&fixture, &dir).await;
    let (bytes, device, commits) = (written_bytes(), device_bytes(&dir), fixture.vendor.context.probe.commits());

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
    let per_event = |(before, after): (u64, u64)| (after - before) as f64 / events;
    let bytes_per_event = bytes.zip(written_bytes()).map(per_event);
    let device_bytes_per_event = device.zip(device_bytes(&dir)).map(per_event);

    fixture.shutdown().await;
    fs::remove_dir_all(&dir).unwrap();
    took.sort_by(f64::total_cmp);
    Run {
        bytes_per_event,
        device_bytes_per_event,
        settings,
        commits_per_event: commits as f64 / events,
        p50_us: percentile(&took, 50),
        p95_us: percentile(&took, 95),
    }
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
        // A figure some run could not read is not reported.
        let counted = |pick: fn(&Run) -> Option<f64>, missing: &str| {
            let values: Vec<f64> = runs.iter().filter_map(pick).collect();
            if values.len() == RUNS {
                format!("{:.0}", median(values))
            } else {
                format!("skipped (no {missing})")
            }
        };
        let bytes = counted(|run| run.bytes_per_event, "/proc/self/io");
        let device = counted(|run| run.device_bytes_per_event, "/sys/dev/block");
        println!("{}", runs[0].settings);
        println!(
            "{}: bytes/event={bytes} device bytes/event={device} commits/event={:.3} append p50={:.0}us p95={:.0}us",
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
