//! Checks over a fake adapter and the quota topic over a fake clock.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_platform::clock::{Clock, FakeClock};
use fugue_platform::errcode::{Code, Error};
use fugue_vendor_contract::{
    AccountHome, AccountVendor, Accounts, Adapter, CheckOutcome, LoginState, Probe, RateLimit, Session, Spawning, StartSpec, Window,
};
use futures::future::BoxFuture;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::check::Checks;
use super::quota;
use crate::config::LogLevel;
use crate::events::{EventHub, Subscription};
use crate::log::HostLogger;

/// What a probe of [`Fake`] does.
enum Answer {
    /// Answers once released.
    Held(Arc<Notify>),
    Stale(Arc<Notify>),
    /// Lasts until canceled.
    Never,
    Fails(Code),
}

struct Fake {
    answer: Answer,
    probes: AtomicUsize,
    /// The probes that saw their cancel and ended by themselves.
    killed: AtomicUsize,
}

impl Adapter for Fake {
    fn probe<'a>(&'a self, _: &'a AccountHome, cancel: &'a CancellationToken) -> BoxFuture<'a, Result<Probe, Error>> {
        let first = self.probes.fetch_add(1, Ordering::SeqCst) == 0;
        Box::pin(async move {
            let mut login = LoginState::LoggedIn;
            match &self.answer {
                Answer::Held(release) => release.notified().await,
                // The first answers late that nobody is logged in; the next answers at once.
                Answer::Stale(release) => {
                    if first {
                        release.notified().await;
                        login = LoginState::LoggedOut;
                    }
                }
                Answer::Never => {
                    cancel.cancelled().await;
                    self.killed.fetch_add(1, Ordering::SeqCst);
                    return Err(Error::new(Code::Canceled, "the probe was canceled"));
                }
                Answer::Fails(code) => return Err(Error::new(*code, "the CLI refused")),
            }
            Ok(Probe { path: "claude".into(), version: "1".to_owned(), login, own_sign_in: true, capability: Default::default() })
        })
    }

    fn probe_in<'a>(
        &'a self,
        home: &'a AccountHome,
        _: &'a std::path::Path,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Probe, Error>> {
        self.probe(home, cancel)
    }

    fn start<'a>(&'a self, _: &'a StartSpec, _: Spawning) -> BoxFuture<'a, Result<Box<dyn Session>, Error>> {
        Box::pin(async { Err(Error::new(Code::Internal, "a check starts no session")) })
    }

    fn shutdown(&self, _: Duration) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// A directory for the log, removed with the value.
struct Dir(std::path::PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn logger() -> (Dir, Arc<HostLogger>) {
    static DIRS: AtomicUsize = AtomicUsize::new(0);
    let name = format!("fga-{}-{}", std::process::id(), DIRS.fetch_add(1, Ordering::Relaxed));
    let dir = Dir(std::env::temp_dir().join(name));
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700).create(&dir.0).unwrap();
    let logger = HostLogger::open(&dir.0, fugue_rpc::current_euid().unwrap(), LogLevel::Error).unwrap();
    (dir, Arc::new(logger))
}

fn registry(clock: &Arc<FakeClock>) -> Arc<Accounts> {
    let claude = AccountVendor { name: "claude".to_owned(), direct_quota: true };
    Arc::new(Accounts::new(Arc::clone(clock) as _, &[claude]))
}

struct Rig {
    checks: Arc<Checks>,
    registry: Arc<Accounts>,
    fake: Arc<Fake>,
    stop: CancellationToken,
    _dir: Dir,
}

fn rig(answer: Answer) -> Rig {
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_secs(1_793_613_600)));
    let (registry, (dir, logger)) = (registry(&clock), logger());
    let fake = Arc::new(Fake { answer, probes: AtomicUsize::new(0), killed: AtomicUsize::new(0) });
    let adapters = HashMap::from([("claude".to_owned(), Arc::clone(&fake) as Arc<dyn Adapter>)]);
    let stop = CancellationToken::new();
    let checks = Checks::new(adapters, Arc::clone(&registry), logger, TaskTracker::new(), stop.clone());
    Rig { checks, registry, fake, stop, _dir: dir }
}

fn recorded(registry: &Accounts) -> CheckOutcome {
    registry.account("claude", "").unwrap().check_outcome
}

#[tokio::test]
async fn callers_at_once_share_one_probe() {
    let release = Arc::new(Notify::new());
    let rig = rig(Answer::Held(Arc::clone(&release)));
    let (first, second) = (rig.checks.shared("claude"), rig.checks.shared("claude"));
    release.notify_one();
    assert_eq!((first.await.outcome, second.await.outcome), (CheckOutcome::Ok, CheckOutcome::Ok));
    assert_eq!(rig.fake.probes.load(Ordering::SeqCst), 1);
    // One that has ended is not joined.
    release.notify_one();
    rig.checks.shared("claude").await;
    assert_eq!(rig.fake.probes.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn a_stalled_cli_is_a_timed_out_check() {
    let rig = rig(Answer::Never);
    let began = tokio::time::Instant::now();
    assert_eq!(rig.checks.shared("claude").await.outcome, CheckOutcome::TimedOut);
    assert_eq!(began.elapsed().as_secs(), 10);
    assert_eq!(recorded(&rig.registry), CheckOutcome::TimedOut);
    assert_eq!(rig.fake.killed.load(Ordering::SeqCst), 1, "the probe was dropped, not ended");
}

#[tokio::test]
async fn a_failed_probe_is_recorded_and_teaches_no_login() {
    for (code, outcome) in [(Code::NotFound, CheckOutcome::NotInstalled), (Code::Internal, CheckOutcome::Failed)] {
        let rig = rig(Answer::Fails(code));
        assert_eq!(rig.checks.probe("claude", &rig.stop).await, (outcome, LoginState::Unknown));
        assert_eq!(recorded(&rig.registry), outcome);
    }
}

#[tokio::test]
async fn closing_ends_a_check_under_way() {
    let rig = rig(Answer::Never);
    let check = rig.checks.shared("claude");
    // Let the probe start: one never started has nothing to end.
    tokio::task::yield_now().await;
    rig.stop.cancel();
    assert_eq!(check.await.outcome, CheckOutcome::Failed);
    assert_eq!(recorded(&rig.registry), CheckOutcome::None);
    assert_eq!(rig.fake.killed.load(Ordering::SeqCst), 1, "the probe was dropped, not ended");
}

#[tokio::test]
async fn a_check_begun_before_a_newer_one_does_not_overwrite_its_login() {
    let release = Arc::new(Notify::new());
    let rig = rig(Answer::Stale(Arc::clone(&release)));
    let shared = rig.checks.shared("claude");
    tokio::task::yield_now().await;
    // What a login does once its CLI ended.
    assert_eq!(rig.checks.probe("claude", &rig.stop).await, (CheckOutcome::Ok, LoginState::LoggedIn));
    release.notify_one();
    assert_eq!(shared.await.outcome, CheckOutcome::Ok);
    assert_eq!(rig.registry.account("claude", "").unwrap().login, LoginState::LoggedIn);
    // Nor what later probes are answered with.
    assert_eq!(rig.checks.kept("claude").unwrap().probe.unwrap().login, LoginState::LoggedIn);
}

#[tokio::test(start_paused = true)]
async fn a_check_answers_later_probes_for_a_while() {
    for (answer, lasts) in [(Answer::Held(Arc::new(Notify::new())), 60), (Answer::Fails(Code::Internal), 15)] {
        if let Answer::Held(release) = &answer {
            release.notify_one();
        }
        let rig = rig(answer);
        assert!(rig.checks.kept("claude").is_none());
        rig.checks.probe("claude", &rig.stop).await;
        tokio::time::advance(Duration::from_secs(lasts) - Duration::from_millis(1)).await;
        let kept = rig.checks.kept("claude").unwrap();
        assert_eq!(kept.probe.is_some(), kept.outcome == CheckOutcome::Ok);
        tokio::time::advance(Duration::from_millis(1)).await;
        assert!(rig.checks.kept("claude").is_none(), "kept longer than {lasts}s");
    }
}

async fn next(events: &mut Subscription) -> String {
    // Paused time runs to this limit as soon as nothing else can happen.
    let event = tokio::time::timeout(Duration::from_secs(3600), events.next()).await.unwrap().unwrap();
    String::from_utf8(event.payload.to_vec()).unwrap()
}

/// Blocks Claude until a reset a minute away, passes it, and takes the event that says so. The
/// publisher's own wait brings that one: nothing else changes the registry.
async fn passes_the_reset(publisher_waits_first: bool) {
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_secs(1_793_613_600)));
    let (registry, (_dir, logger)) = (registry(&clock), logger());
    let hub = EventHub::new("boot".to_owned());
    let (tasks, stop) = (TaskTracker::new(), CancellationToken::new());
    quota::open(&hub, &registry, &logger, Arc::clone(&clock) as _, &tasks, stop.clone()).unwrap();
    let mut events = hub.subscribe("quota", None).await.unwrap();
    events.take_snapshot().unwrap();

    let window = Window {
        name: "five_hour".to_owned(),
        utilization: 1.0,
        resets_at: Some(UNIX_EPOCH + Duration::from_secs(1_793_613_600 + 60)),
        status: "rejected".to_owned(),
        group: String::new(),
        label: String::new(),
    };
    registry.observe_quota("claude", "", &RateLimit { windows: vec![window], complete: true });
    next(&mut events).await;
    assert!(!registry.quota_allows("claude"));
    if publisher_waits_first {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    clock.advance(Duration::from_secs(60));
    next(&mut events).await;
    assert!(registry.quota_allows("claude"));

    stop.cancel();
    tasks.close();
    tasks.wait().await;
}

#[tokio::test(start_paused = true)]
async fn a_passed_reset_is_published() {
    passes_the_reset(true).await;
}

#[tokio::test(start_paused = true)]
async fn a_reset_that_passes_before_the_publisher_waits_is_published() {
    passes_the_reset(false).await;
}

/// The clock of [`a_reset_that_passes_while_an_account_is_published_is_published_too`]: a minute
/// passes right after the reading that `left` counts down to.
struct Jumping {
    clock: FakeClock,
    left: AtomicUsize,
}

impl Clock for Jumping {
    fn now(&self) -> SystemTime {
        let now = self.clock.now();
        let left = self.left.load(Ordering::SeqCst);
        if left > 0 {
            self.left.store(left - 1, Ordering::SeqCst);
        }
        if left == 1 {
            self.clock.advance(Duration::from_secs(60));
        }
        now
    }
}

#[tokio::test(start_paused = true)]
async fn a_reset_that_passes_while_an_account_is_published_is_published_too() {
    let start = UNIX_EPOCH + Duration::from_secs(1_793_613_600);
    let clock = Arc::new(Jumping { clock: FakeClock::new(start), left: AtomicUsize::new(0) });
    let claude = AccountVendor { name: "claude".to_owned(), direct_quota: true };
    let registry = Arc::new(Accounts::new(Arc::clone(&clock) as _, &[claude]));
    let (_dir, logger) = logger();
    let hub = EventHub::new("boot".to_owned());
    let (tasks, stop) = (TaskTracker::new(), CancellationToken::new());
    quota::open(&hub, &registry, &logger, Arc::clone(&clock) as _, &tasks, stop.clone()).unwrap();
    let mut events = hub.subscribe("quota", None).await.unwrap();
    events.take_snapshot().unwrap();
    // The publisher waits for a change.
    tokio::time::sleep(Duration::from_millis(1)).await;

    let window = Window {
        name: "five_hour".to_owned(),
        utilization: 1.0,
        resets_at: Some(start + Duration::from_secs(60)),
        status: "rejected".to_owned(),
        group: String::new(),
        label: String::new(),
    };
    // The third reading is the first that the publishing makes: the registry reads once to take
    // the windows, once more inside the publishing for each thing it asks.
    clock.left.store(2, Ordering::SeqCst);
    registry.observe_quota("claude", "", &RateLimit { windows: vec![window], complete: true });
    while next(&mut events).await.contains(r#""state":"paused""#) {}

    stop.cancel();
    tasks.close();
    tasks.wait().await;
}
