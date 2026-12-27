use super::*;

use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

use fugue_rpc::{ErrorCode, ShutdownHandle};
use futures::{poll, StreamExt};

/// Slots under a configuration the test changes, with a log of their own.
struct Under {
    slots: Arc<HeavySlots>,
    commands: Arc<AtomicI64>,
    seconds: Arc<AtomicI64>,
    broken: Arc<std::sync::atomic::AtomicBool>,
    logger: Arc<HostLogger>,
    dir: std::path::PathBuf,
}

impl Drop for Under {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn under(commands: i64, seconds: i64) -> Under {
    static DIRS: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("fugue-heavy-{}-{}", std::process::id(), DIRS.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let logger = Arc::new(HostLogger::open(&dir, fugue_rpc::current_euid().unwrap(), LogLevel::Info).unwrap());
    let (commands, seconds) = (Arc::new(AtomicI64::new(commands)), Arc::new(AtomicI64::new(seconds)));
    let broken = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let read = (Arc::clone(&commands), Arc::clone(&seconds), Arc::clone(&broken));
    let configured: Configured = Box::new(move || {
        let answer = match read.2.load(Ordering::SeqCst) {
            true => Err(rpc_error(&Error::new(Code::WorkspaceConfigInvalid, "workspace configuration is invalid"))),
            false => Ok((read.0.load(Ordering::SeqCst), read.1.load(Ordering::SeqCst))),
        };
        std::future::ready(answer).boxed()
    });
    let state = HostState::for_test(ShutdownHandle::new().0);
    let slots = HeavySlots::new(configured, state, Arc::clone(&logger));
    Under { slots, commands, seconds, broken, logger, dir }
}

async fn take(slots: &Arc<HeavySlots>) -> Granted {
    soon(slots.acquire(&mut never_lost())).await.unwrap()
}

/// What `waited` comes to, which is due at once: a slot that is never given back fails the test.
async fn soon<F: std::future::IntoFuture>(waited: F) -> F::Output {
    let done = tokio::time::timeout(Duration::from_secs(30), waited).await;
    assert!(done.is_ok(), "it never came");
    done.unwrap()
}

/// Lets the tasks of the holders run until `held` slots are taken.
async fn until_held(slots: &HeavySlots, held: usize) {
    for _ in 0..1000 {
        if slots.held() == held {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("{} slots are held, not {held}", slots.held());
}

#[tokio::test]
async fn there_are_the_configured_slots_read_anew_for_every_grant() {
    let under = under(2, 0);
    let (first, _second) = (take(&under.slots).await, take(&under.slots).await);
    let mut lost = never_lost();
    let mut third = Box::pin(under.slots.acquire(&mut lost));
    assert!(poll!(&mut third).is_pending());
    drop(first);
    let third = soon(third).await.unwrap();
    under.commands.store(3, Ordering::SeqCst);
    let fourth = take(&under.slots).await;
    assert_eq!(under.slots.held(), 3);
    drop((third, fourth));
    assert_eq!(under.slots.held(), 1);
}

#[tokio::test]
async fn unset_there_is_one_slot_per_four_processors() {
    let under = under(0, 0);
    let mut held = Vec::new();
    for _ in 0..per_processors() {
        held.push(take(&under.slots).await);
    }
    assert!(poll!(Box::pin(under.slots.acquire(&mut never_lost()))).is_pending());
    let cores = std::thread::available_parallelism().unwrap().get();
    assert_eq!(held.len(), (cores / 4).max(1));
}

#[tokio::test]
async fn a_newcomer_does_not_pass_a_waiter() {
    let under = under(1, 0);
    let held = take(&under.slots).await;
    let (mut a, mut b) = (never_lost(), never_lost());
    let mut first = Box::pin(under.slots.acquire(&mut a));
    assert!(poll!(&mut first).is_pending());
    drop(held);
    // Asks before the woken waiter has run.
    let mut second = Box::pin(under.slots.acquire(&mut b));
    assert!(poll!(&mut second).is_pending(), "the newcomer took the slot");
    let first = soon(first).await.unwrap();
    assert!(poll!(&mut second).is_pending());
    drop(first);
    soon(second).await.unwrap();
}

#[tokio::test]
async fn a_caller_brings_a_raised_number_of_slots_to_those_who_wait() {
    let under = under(1, 0);
    let _held = take(&under.slots).await;
    let (mut a, mut b, mut c) = (never_lost(), never_lost(), never_lost());
    let mut first = Box::pin(under.slots.acquire(&mut a));
    let mut second = Box::pin(under.slots.acquire(&mut b));
    assert!(poll!(&mut first).is_pending());
    assert!(poll!(&mut second).is_pending());
    // Takes the wake-up the second one gave, while there is still one slot.
    assert!(poll!(&mut first).is_pending());
    under.commands.store(3, Ordering::SeqCst);
    let mut newcomer = Box::pin(under.slots.acquire(&mut c));
    assert!(poll!(&mut newcomer).is_pending(), "the newcomer passed those who wait");
    let _first = soon(first).await.unwrap();
    let _second = soon(second).await.unwrap();
    assert!(poll!(&mut newcomer).is_pending());
    assert_eq!(under.slots.held(), 3);
}

#[tokio::test]
async fn a_dropped_wait_takes_nothing_and_holds_up_nobody() {
    let under = under(1, 0);
    let held = take(&under.slots).await;
    let mut lost = never_lost();
    let mut given_up = Box::pin(under.slots.acquire(&mut lost));
    assert!(poll!(&mut given_up).is_pending());
    drop(given_up);
    drop(held);
    let _next = take(&under.slots).await;
    assert_eq!(under.slots.held(), 1);
}

#[tokio::test]
async fn a_configuration_that_cannot_be_read_refuses_and_takes_nothing() {
    let under = under(1, 0);
    under.broken.store(true, Ordering::SeqCst);
    let refused = under.slots.acquire(&mut never_lost()).await.err().unwrap();
    assert_eq!(refused.code(), ErrorCode::InvalidArgument);
    assert_eq!(under.slots.held(), 0);
    under.broken.store(false, Ordering::SeqCst);
    let _next = take(&under.slots).await;
}

#[tokio::test]
async fn the_stream_grants_once_holds_and_gives_back_when_dropped() {
    let under = under(1, 0);
    let mut stream = take(&under.slots).await.stream("granted", never_lost());
    assert_eq!(soon(stream.next()).await.unwrap().unwrap(), "granted");
    assert!(poll!(stream.next()).is_pending());
    assert_eq!(under.slots.held(), 1);
    drop(stream);
    until_held(&under.slots, 0).await;
}

#[tokio::test(start_paused = true)]
async fn a_slot_is_given_back_at_its_limit_though_nobody_reads_the_stream() {
    let under = under(1, 60);
    let mut stream = take(&under.slots).await.stream((), never_lost());
    tokio::time::sleep(Duration::from_secs(59)).await;
    assert_eq!(under.slots.held(), 1);
    tokio::time::sleep(Duration::from_secs(2)).await;
    until_held(&under.slots, 0).await;
    // The slot is another's to take: a grant read only now would be false.
    let refused = soon(stream.next()).await.unwrap().err().unwrap();
    assert_eq!(refused.code(), ErrorCode::Unavailable);
    assert!(soon(stream.next()).await.is_none());
    let log = std::fs::read_to_string(under.logger.path()).unwrap();
    assert!(log.contains("heavy command slot hold limit exceeded"), "{log}");
}

#[tokio::test(start_paused = true)]
async fn a_client_that_has_its_grant_is_told_that_the_limit_took_its_slot() {
    let under = under(1, 60);
    let mut stream = take(&under.slots).await.stream((), never_lost());
    assert!(soon(stream.next()).await.unwrap().is_ok());
    tokio::time::sleep(Duration::from_secs(61)).await;
    assert!(soon(stream.next()).await.is_none());
    assert_eq!(under.slots.held(), 0);
}

#[tokio::test]
async fn a_slot_lost_before_its_grant_is_read_is_not_granted() {
    let under = under(1, 0);
    let (lose, lost) = oneshot::channel::<()>();
    let lost: Lost = async move {
        let _ = lost.await;
        rpc_error(&Error::new(Code::PermissionDenied, "gone"))
    }
    .boxed();
    let mut unread = take(&under.slots).await.stream((), lost);
    lose.send(()).unwrap();
    until_held(&under.slots, 0).await;
    let _next = take(&under.slots).await;
    assert_eq!(soon(unread.next()).await.unwrap().err().unwrap().code(), ErrorCode::PermissionDenied);
    assert!(soon(unread.next()).await.is_none());
}

#[tokio::test]
async fn a_slot_the_end_of_the_host_took_before_its_grant_is_read_is_not_granted() {
    let under = under(1, 0);
    let mut unread = take(&under.slots).await.stream((), never_lost());
    under.slots.state.trigger_shutdown(false, "shutdown");
    until_held(&under.slots, 0).await;
    assert_eq!(soon(unread.next()).await.unwrap().err().unwrap().code(), ErrorCode::Unavailable);
    assert!(soon(unread.next()).await.is_none());
}

#[tokio::test(start_paused = true)]
async fn with_no_limit_a_slot_is_held_for_as_long_as_its_stream() {
    let under = under(1, 60);
    under.seconds.store(0, Ordering::SeqCst);
    let _stream = take(&under.slots).await.stream((), never_lost());
    tokio::time::sleep(Duration::from_secs(7 * 24 * 3600)).await;
    assert_eq!(under.slots.held(), 1);
}

#[tokio::test]
async fn a_loss_ends_the_holder_and_refuses_the_waiter() {
    let under = under(1, 0);
    let (lose, lost) = oneshot::channel::<()>();
    let lost: Lost = async move {
        let _ = lost.await;
        rpc_error(&Error::new(Code::PermissionDenied, "gone"))
    }
    .boxed();
    let mut stream = take(&under.slots).await.stream((), lost);
    assert!(soon(stream.next()).await.unwrap().is_ok());
    let (refuse, refused) = oneshot::channel::<()>();
    let mut refused: Lost = async move {
        let _ = refused.await;
        rpc_error(&Error::new(Code::PermissionDenied, "gone"))
    }
    .boxed();
    let mut waiter = Box::pin(under.slots.acquire(&mut refused));
    assert!(poll!(&mut waiter).is_pending());
    refuse.send(()).unwrap();
    assert_eq!(soon(waiter).await.err().unwrap().code(), ErrorCode::PermissionDenied);
    assert_eq!(under.slots.held(), 1, "the waiter's loss freed another's slot");
    lose.send(()).unwrap();
    assert!(soon(stream.next()).await.is_none());
    assert_eq!(under.slots.held(), 0);
}

/// A loss that is already there when the slot comes free is looked at first.
#[tokio::test]
async fn a_waiter_that_is_lost_as_the_slot_comes_free_is_refused() {
    let under = under(1, 0);
    let held = take(&under.slots).await;
    let (refuse, refused) = oneshot::channel::<()>();
    let mut refused: Lost = async move {
        let _ = refused.await;
        rpc_error(&Error::new(Code::PermissionDenied, "gone"))
    }
    .boxed();
    let mut waiter = Box::pin(under.slots.acquire(&mut refused));
    assert!(poll!(&mut waiter).is_pending());
    drop(held);
    refuse.send(()).unwrap();
    assert_eq!(soon(waiter).await.err().unwrap().code(), ErrorCode::PermissionDenied);
    assert_eq!(under.slots.held(), 0);
}

#[tokio::test]
async fn the_end_of_the_host_ends_holders_and_waiters_and_grants_nothing_more() {
    let under = under(1, 0);
    let mut stream = take(&under.slots).await.stream((), never_lost());
    assert!(soon(stream.next()).await.unwrap().is_ok());
    let mut lost = never_lost();
    let mut waiter = Box::pin(under.slots.acquire(&mut lost));
    assert!(poll!(&mut waiter).is_pending());
    under.slots.state.trigger_shutdown(false, "shutdown");
    assert!(soon(stream.next()).await.is_none());
    assert_eq!(soon(waiter).await.err().unwrap().code(), ErrorCode::Unavailable);
    assert_eq!(under.slots.acquire(&mut never_lost()).await.err().unwrap().code(), ErrorCode::Unavailable);
    assert_eq!(under.slots.held(), 0);
}

/// The release and the wake-up for the shutdown race across threads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slot_freed_by_shutdown_is_not_granted_to_a_waiter() {
    for round in 0..4000 {
        let under = under(1, 0);
        let held = take(&under.slots).await;
        let waiters: Vec<_> = (0..4)
            .map(|_| {
                let slots = Arc::clone(&under.slots);
                tokio::spawn(async move { slots.acquire(&mut never_lost()).await.is_ok() })
            })
            .collect();
        for _ in 0..round % 8 {
            tokio::task::yield_now().await;
        }
        under.slots.state.trigger_shutdown(false, "shutdown");
        drop(held);
        for waiter in waiters {
            assert!(!soon(waiter).await.unwrap(), "round {round}: the slot was granted after shutdown started");
        }
    }
}
