//! The panic hook. What reaches stderr is only visible from outside the process, so the test runs
//! itself again.

#![allow(clippy::disallowed_methods)]

use std::num::NonZeroUsize;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::errcode::Error;
use crate::supervise::Supervisor;

const CHILD: &str = "FUGUE_PANIC_HOOK_CHILD";

struct PanicsOnDrop;

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("sk-live-in-a-destructor");
    }
}

/// Panics everywhere a value could reach stderr from.
async fn panic_everywhere() {
    let supervisor = Supervisor::new(&CancellationToken::new(), NonZeroUsize::MIN.saturating_add(7), |_, _| {});
    let body = supervisor.spawn("body", |_| async { panic!("sk-live-in-the-body") }).unwrap();
    assert!(body.wait().await.is_err());
    let closure = supervisor.spawn("closure", |_| -> std::future::Ready<Result<(), Error>> { panic!("sk-live-in-the-closure") }).unwrap();
    assert!(closure.wait().await.is_err());
    // The supervisor drops the caught payload, and dropping this one panics again.
    let payload = supervisor.spawn("payload", |_| async { std::panic::panic_any(PanicsOnDrop) }).unwrap();
    assert!(payload.wait().await.is_err());
    let destructor = supervisor
        .spawn("destructor", |_| async {
            let _guard = PanicsOnDrop;
            std::future::pending().await
        })
        .unwrap();
    tokio::task::yield_now().await;
    let _ = supervisor.shutdown(Duration::ZERO).await;
    assert!(destructor.wait().await.is_err());
    assert!(tokio::task::spawn_blocking(|| panic!("sk-live-in-spawn-blocking")).await.is_err());
    assert!(tokio::spawn(async { panic!("sk-live-in-a-bare-spawn") }).await.is_err());
    assert!(std::thread::spawn(|| panic!("sk-live-in-a-thread")).join().is_err());
}

#[test]
fn after_install_no_panic_value_reaches_stderr() {
    if std::env::var_os(CHILD).is_some() {
        crate::panics::install();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        runtime.block_on(panic_everywhere());
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "tests::panics::after_install_no_panic_value_reaches_stderr", "--nocapture"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stderr}{stdout}");
    assert!(!stderr.contains("sk-live") && !stdout.contains("sk-live"), "{stderr}{stdout}");
    let lines = stderr.lines().filter(|line| line.starts_with("thread ") && line.contains(" panicked at ")).count();
    // Seven panics, and one more for each of the two that drop a `PanicsOnDrop`.
    assert!(lines >= 8, "{stderr}");
    assert!(stderr.contains(" task "), "{stderr}");
}
