//! Supervised tasks: results, panics, cancellation, the task cap and the bounded shutdown.

use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::errcode::{Code, Error};
use crate::supervise::{Supervisor, Task};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

type Reports = Arc<Mutex<Vec<(&'static str, String)>>>;

const DEADLINE: Duration = Duration::from_secs(5);

fn supervisor(limit: usize) -> (Supervisor, CancellationToken, Reports) {
    let parent = CancellationToken::new();
    let reports = Reports::default();
    let seen = Arc::clone(&reports);
    let supervisor = Supervisor::new(&parent, NonZeroUsize::new(limit).unwrap(), move |name, err| {
        seen.lock().unwrap().push((name, err.to_string()));
    });
    (supervisor, parent, reports)
}

/// A task that returns `Ok` once cancelled.
fn waiter(supervisor: &Supervisor) -> Task {
    supervisor
        .spawn("waiter", |stop| async move {
            stop.cancelled().await;
            Ok(())
        })
        .unwrap()
}

fn code(result: Result<Task, Error>) -> Code {
    result.unwrap_err().code()
}

#[tokio::test]
async fn wait_gives_the_result_and_failures_are_reported() {
    let (supervisor, _parent, reports) = supervisor(8);
    supervisor.spawn("ok", |_| async { Ok(()) }).unwrap().wait().await.unwrap();
    let failing = supervisor.spawn("failing", |_| async { Err(Error::new(Code::Unavailable, "work failed")) }).unwrap();
    assert_eq!(failing.name(), "failing");
    assert_eq!(failing.wait().await.unwrap_err().to_string(), "unavailable: work failed");
    let stopped = supervisor.spawn("stopped", |_| async { Err(Error::new(Code::Canceled, "stopped")) }).unwrap();
    assert_eq!(stopped.wait().await.unwrap_err().code(), Code::Canceled);
    assert_eq!(*reports.lock().unwrap(), [("failing", "unavailable: work failed".to_owned())]);
}

#[tokio::test]
async fn a_panic_becomes_an_internal_error_without_its_value() {
    let (supervisor, _parent, reports) = supervisor(8);
    let task = supervisor.spawn("boom", |_| async { panic!("sk-live-0123456789") }).unwrap();
    assert_eq!(task.wait().await.unwrap_err().to_string(), "internal: task boom panicked");
    assert_eq!(*reports.lock().unwrap(), [("boom", "internal: task boom panicked".to_owned())]);
    assert_eq!(supervisor.running(), 0);
}

/// What reaches stderr is only visible from outside the process, so the test runs itself again.
#[test]
fn a_panic_value_never_reaches_stderr() {
    const CHILD: &str = "FUGUE_SUPERVISE_PANIC_CHILD";
    if std::env::var_os(CHILD).is_some() {
        struct PanicsOnDrop;
        impl Drop for PanicsOnDrop {
            fn drop(&mut self) {
                panic!("sk-live-in-a-destructor");
            }
        }
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        runtime.block_on(async {
            let (supervisor, _parent, _reports) = supervisor(8);
            let body = supervisor.spawn("in-body", |_| async { panic!("sk-live-in-the-body") }).unwrap();
            assert!(body.wait().await.is_err());
            let closure =
                supervisor.spawn("in-closure", |_| -> std::future::Ready<Result<(), Error>> { panic!("sk-live-in-the-closure") }).unwrap();
            assert!(closure.wait().await.is_err());
            let destructor = supervisor
                .spawn("in-destructor", |_| async {
                    let _guard = PanicsOnDrop;
                    std::future::pending().await
                })
                .unwrap();
            tokio::task::yield_now().await;
            let _ = supervisor.shutdown(Duration::ZERO).await;
            assert!(destructor.wait().await.is_err());
        });
        assert!(std::panic::catch_unwind(|| panic!("outside-any-task")).is_err());
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "tests::supervise::a_panic_value_never_reaches_stderr", "--nocapture"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stderr}{stdout}");
    assert!(!stderr.contains("sk-live") && !stdout.contains("sk-live"), "{stderr}{stdout}");
    for name in ["in-body", "in-closure", "in-destructor"] {
        assert!(stderr.contains(&format!("task {name} panicked at ")), "{stderr}");
    }
    // Other panics still reach the previous hook.
    assert!(stderr.contains("outside-any-task"), "{stderr}");
}

#[tokio::test]
async fn stop_cancels_one_task_and_the_parent_cancels_all() {
    let (supervisor, parent, _reports) = supervisor(8);
    let first = waiter(&supervisor);
    let second = waiter(&supervisor);
    first.stop();
    first.wait().await.unwrap();
    assert!(!second.is_finished());
    parent.cancel();
    second.wait().await.unwrap();
    assert_eq!(code(supervisor.spawn("late", |_| async { Ok(()) })), Code::Canceled);
}

#[tokio::test]
async fn the_token_is_cancelled_when_the_task_returns() {
    let (supervisor, _parent, _reports) = supervisor(8);
    let (send, receive) = oneshot::channel();
    let task = supervisor
        .spawn("owner", |stop| async move {
            send.send(stop).unwrap();
            Ok(())
        })
        .unwrap();
    task.wait().await.unwrap();
    assert!(receive.await.unwrap().is_cancelled());
}

#[tokio::test]
async fn a_full_supervisor_refuses_until_a_task_ends() {
    let (supervisor, _parent, _reports) = supervisor(1);
    let first = waiter(&supervisor);
    assert_eq!(code(supervisor.spawn("second", |_| async { Ok(()) })), Code::Unavailable);
    first.stop();
    first.wait().await.unwrap();
    supervisor.spawn("third", |_| async { Ok(()) }).unwrap().wait().await.unwrap();
}

#[tokio::test]
async fn an_unnamed_task_does_not_start() {
    let (supervisor, _parent, _reports) = supervisor(1);
    assert_eq!(code(supervisor.spawn("", |_| async { Ok(()) })), Code::InvalidArgument);
    assert_eq!(supervisor.running(), 0);
}

#[test]
fn outside_a_runtime_nothing_starts() {
    let (supervisor, _parent, _reports) = supervisor(1);
    assert_eq!(code(supervisor.spawn("lost", |_| async { Ok(()) })), Code::FailedPrecondition);
}

#[tokio::test(start_paused = true)]
async fn shutdown_waits_for_tasks_that_stop() {
    let (supervisor, _parent, _reports) = supervisor(8);
    let tasks = [waiter(&supervisor), waiter(&supervisor)];
    supervisor.shutdown(DEADLINE).await.unwrap();
    assert_eq!(supervisor.running(), 0);
    for task in tasks {
        task.wait().await.unwrap();
    }
    assert_eq!(code(supervisor.spawn("late", |_| async { Ok(()) })), Code::Canceled);
}

#[tokio::test(start_paused = true)]
async fn shutdown_drops_what_ignores_cancellation_at_the_deadline() {
    let (supervisor, _parent, reports) = supervisor(8);
    let (held, dropped) = oneshot::channel::<()>();
    let deaf = supervisor
        .spawn("deaf", |_| async move {
            let _held = held;
            std::future::pending().await
        })
        .unwrap();
    let started = tokio::time::Instant::now();
    let err = supervisor.shutdown(DEADLINE).await.unwrap_err();
    assert_eq!(started.elapsed(), DEADLINE);
    assert_eq!(err.to_string(), "deadline_exceeded: 1 tasks did not stop in time");
    assert!(dropped.await.is_err(), "the task's state was not dropped");
    assert_eq!(deaf.wait().await.unwrap_err().code(), Code::Canceled);
    assert!(reports.lock().unwrap().is_empty());
}

#[tokio::test]
async fn dropping_the_supervisor_cancels_its_tasks() {
    let (supervisor, _parent, _reports) = supervisor(8);
    let task = waiter(&supervisor);
    drop(supervisor);
    task.wait().await.unwrap();
}
