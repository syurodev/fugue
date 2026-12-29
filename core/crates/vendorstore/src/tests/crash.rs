//! A process killed between enqueue and commit: this test binary runs itself as the victim.

#![allow(clippy::disallowed_methods)]

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;

use super::*;

const VICTIM_DIR: &str = "FUGUE_VENDORSTORE_VICTIM_DIR";

/// Commits one event per session, then stops for good right before the commit of a batch of four,
/// having said so.
#[tokio::test]
#[ignore = "the child process of the kill test"]
async fn victim() {
    let Some(dir) = std::env::var_os(VICTIM_DIR) else { return };
    let fixture = open(&PathBuf::from(dir), Config::default()).await;
    let ids = ["a", "b", "c", "d"];
    for id in ids {
        fixture.session(id).await;
        fixture.vendor.append(id, 1, sealed(b"acknowledged")).await.unwrap();
        println!("\nacknowledged {id} 2");
    }
    fixture.vendor.context.probe.set_hook(|| {
        println!("\nbefore commit");
        std::io::stdout().flush().unwrap();
        loop {
            std::thread::park();
        }
    });
    let held = fixture.hold_storage().await;
    let tasks: Vec<_> = ids
        .into_iter()
        .map(|id| {
            let vendor = Arc::clone(&fixture.vendor);
            tokio::spawn(async move {
                vendor.append(id, 2, sealed(b"never")).await.unwrap();
                println!("\nacknowledged {id} 3");
            })
        })
        .collect();
    tokio::task::yield_now().await;
    held.release().await;
    for task in tasks {
        task.await.unwrap();
    }
}

#[tokio::test]
async fn a_kill_before_commit_loses_only_what_was_not_acknowledged() {
    let dir = TempDir::new();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "tests::crash::victim", "--ignored", "--nocapture", "--test-threads=1"])
        .env(VICTIM_DIR, dir.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut acknowledged = Vec::new();
    let mut reached = false;
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        if line == "before commit" {
            reached = true;
            break;
        }
        acknowledged.extend(line.strip_prefix("acknowledged ").map(str::to_owned));
    }
    // Our own child, by its handle.
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(reached, "the victim ended before the commit");
    assert_eq!(acknowledged, ["a 2", "b 2", "c 2", "d 2"]);
    // What was acknowledged is still only in the log: no checkpoint ran.
    let log = dir.path().join(format!("{}-wal", fugue_storage::DB_FILE_NAME));
    assert!(std::fs::metadata(log).unwrap().len() > 0);

    let fixture = fixture(&dir).await;
    for id in ["a", "b", "c", "d"] {
        assert_eq!(fixture.vendor.snapshot(id).await.unwrap().last_sequence, 2);
        let events = fixture.vendor.events_since(id, 1, 10).await.unwrap();
        let body = fixture.vendor.open_payload(id, &events[0].payload_id).await.unwrap();
        assert_eq!((events.len(), body.reveal().as_slice()), (1, b"acknowledged".as_slice()));
    }
    assert_eq!(fixture.column("SELECT CAST(COUNT(*) AS TEXT) FROM vendor_payloads").await, ["4"]);
    assert_eq!(fixture.column("PRAGMA integrity_check").await, ["ok"]);
    fixture.shutdown().await;
}
