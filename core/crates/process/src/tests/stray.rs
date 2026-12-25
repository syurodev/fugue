//! What can slip from a spawn, a write, a reap or a sweep.

use std::ffi::OsStr;
#[cfg(target_os = "linux")]
use std::fs;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

#[cfg(target_os = "linux")]
use futures::FutureExt;
use tokio::io::{AsyncRead, AsyncReadExt, ReadBuf};

use super::support::*;
use super::sweep::{fake_proc, stat};
use crate::launch::resolve;
use crate::procfs::Procfs;
use crate::procstat::linux_token;
use crate::stdin::Stdin;
use crate::table::{Entry, SweepResult};
use crate::tracker::Tracker;
#[cfg(target_os = "linux")]
use crate::Event;
use crate::{kind_of, reap, Identity, Kind, LineReader, ReadError, ReapOptions, Reason, StopProof};

/// The fake launcher reports another cgroup until the test places the child, so the spawn is
/// dropped while it still verifies.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_spawn_dropped_while_its_scope_is_verified_kills_the_scope() {
    let roots = Roots::new();
    let unit = "fugue-vendor-sess-drop.scope";
    let kill = roots.scope_dir(unit).join("cgroup.kill");
    write(&kill, "0");
    let (host, events) = host_with(false);
    let mut spawning = Box::pin(host.spawn(roots.vendor("sess-drop", SLEEP, "0::/elsewhere")));
    let spawned = || {
        events.lock().unwrap().iter().find_map(|event| match event {
            Event::Spawned { pid, .. } => Some(*pid),
            _ => None,
        })
    };
    until(|| {
        assert!(spawning.as_mut().now_or_never().is_none());
        spawned().is_some()
    })
    .await;
    let pid = spawned().unwrap();
    let child = Owned::new(pid);
    until(|| roots.proc.join(format!("{pid}/cgroup")).exists()).await;
    roots.place(pid, unit);
    drop(spawning);
    assert_eq!(fs::read_to_string(kill).unwrap(), "1");
    child.gone().await;
}

#[tokio::test]
async fn an_abandoned_write_closes_the_pipe() {
    let (sink, mut peer) = tokio::io::duplex(16);
    let stdin = Stdin::new(Some(sink), None);
    let abandoned = tokio::time::timeout(Duration::from_millis(50), stdin.write_raw(&[b'x'; 100])).await;
    assert!(abandoned.is_err());
    let mut read = Vec::new();
    let end = tokio::time::timeout(Duration::from_secs(20), peer.read_to_end(&mut read)).await;
    assert!(end.is_ok(), "the pipe stayed open");
}

#[test]
fn a_resolved_program_is_absolute() {
    let found = resolve(OsStr::new("./fake-systemd-run.sh"), OsStr::new(""), Some("testdata".as_ref())).unwrap();
    assert!(found.is_absolute(), "{}", found.display());
}

#[tokio::test]
async fn an_earlier_boot_is_proved_without_reading_the_process() {
    let (_dir, root) = fake_proc();
    write(&root.join("10/stat"), "garbage");
    let identity = Identity { pid: 10, start_token: linux_token("earlier", 5), scope_unit: String::new() };
    let mut options = ReapOptions::default();
    options.paths.proc_root = Some(root);
    let outcome = reap(&identity, &options).await;
    assert_eq!(outcome.proof, StopProof::proved(Reason::BootChanged), "{outcome:?}");
}

struct Broken;

impl AsyncRead for Broken {
    fn poll_read(self: Pin<&mut Self>, _: &mut Context<'_>, _: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Err(io::Error::other("broken")))
    }
}

#[tokio::test]
async fn a_failed_read_is_not_a_failed_start() {
    let Err(ReadError::Failed(err)) = LineReader::new(Broken, 16).read_line().await else { panic!("the read succeeded") };
    assert_eq!(kind_of(&err), Some(Kind::ReadFailed));
}

/// A tracked pid that holds another process now is nobody's parent here.
#[test]
fn a_reused_parent_adopts_nothing() {
    let (_dir, root) = fake_proc();
    stat(&root, 10, 1);
    let tracker = Tracker::new(5, "leader", std::sync::Arc::new(Procfs::new(&root)), false);
    tracker.edit(|tracked| drop(tracked.insert(10, "earlier".to_owned())));
    let child = Entry { pid: 11, ppid: 10, pgid: 11, token: "child".to_owned() };
    let scan = tracker.begin();
    tracker.apply(&scan, &SweepResult::Partial { entries: vec![child], listed: [10, 11].into() });
    assert!(!tracker.tracked().contains_key(&11));
}
