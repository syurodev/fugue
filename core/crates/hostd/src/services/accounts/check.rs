//! A check runs a vendor's own version and login status commands and records what they said:
//! the port of `internal/app/vendor_check.go`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{AccountHome, Accounts, Adapter, CheckOutcome, LoginState, Probe};
use futures::future::{BoxFuture, Shared};
use futures::FutureExt;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::config::LogLevel;
use crate::log::HostLogger;

/// A CLI that stalls ends as a failed check.
const CHECK_LIMIT: Duration = Duration::from_secs(10);
/// How long a probe that succeeded answers later reads, and how long any other does: short, so
/// that a fixed state shows soon, and long enough that a hung CLI is not waited out every time.
const PROBE_TTL: Duration = Duration::from_secs(60);
const FAILURE_TTL: Duration = Duration::from_secs(15);

/// What one check found; only a successful one carries the probe.
#[derive(Debug, Clone)]
pub(crate) struct Checked {
    pub(crate) outcome: CheckOutcome,
    pub(crate) probe: Option<Probe>,
}

impl Checked {
    fn failed(outcome: CheckOutcome) -> Self {
        Self { outcome, probe: None }
    }
}

type Flight = Shared<BoxFuture<'static, Checked>>;

pub(super) struct Checks {
    adapters: HashMap<String, Arc<dyn Adapter>>,
    registry: Arc<Accounts>,
    logger: Arc<HostLogger>,
    /// The check of each vendor under way, which concurrent callers share.
    flights: Mutex<HashMap<String, Flight>>,
    /// The last check of each vendor. Every probe writes it, a login's included.
    last: Mutex<HashMap<String, (Instant, Checked)>>,
    tasks: TaskTracker,
    stop: CancellationToken,
}

impl Checks {
    pub(super) fn new(
        adapters: HashMap<String, Arc<dyn Adapter>>,
        registry: Arc<Accounts>,
        logger: Arc<HostLogger>,
        tasks: TaskTracker,
        stop: CancellationToken,
    ) -> Arc<Self> {
        Arc::new(Self { adapters, registry, logger, flights: Mutex::default(), last: Mutex::default(), tasks, stop })
    }

    fn flights(&self) -> MutexGuard<'_, HashMap<String, Flight>> {
        self.flights.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn last(&self) -> MutexGuard<'_, HashMap<String, (Instant, Checked)>> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The last check of `vendor` while it still counts.
    pub(super) fn kept(&self, vendor: &str) -> Option<Checked> {
        let last = self.last();
        let (at, checked) = last.get(vendor)?;
        let ttl = if checked.outcome == CheckOutcome::Ok { PROBE_TTL } else { FAILURE_TTL };
        (at.elapsed() < ttl).then(|| checked.clone())
    }

    fn keep(&self, vendor: &str, checked: Checked) {
        self.last().insert(vendor.to_owned(), (Instant::now(), checked));
    }

    /// Joins the vendor's check under way, or starts one. It runs on a task of its own: a caller
    /// that gives up cancels it for nobody.
    pub(super) fn shared(self: &Arc<Self>, vendor: &str) -> Flight {
        let mut flights = self.flights();
        if let Some(flight) = flights.get(vendor) {
            return flight.clone();
        }
        let (checks, name) = (Arc::clone(self), vendor.to_owned());
        // Spawned under the lock, so it cannot leave the map before it is in it.
        let task = self.tasks.spawn(async move {
            let checked = checks.run(&name, &checks.stop).await.0;
            checks.flights().remove(&name);
            checked
        });
        let flight = task.map(|ended| ended.unwrap_or_else(|_| Checked::failed(CheckOutcome::Failed))).boxed().shared();
        flights.insert(vendor.to_owned(), flight.clone());
        flight
    }

    /// Probes the vendor's default account and records the result, unless something newer was
    /// recorded since it began. The login is `unknown` unless this probe learned it. Cancelling
    /// `stopping` kills the CLI, records nothing and returns once it is gone.
    pub(super) async fn probe(&self, vendor: &str, stopping: &CancellationToken) -> (CheckOutcome, LoginState) {
        let (checked, login) = self.run(vendor, stopping).await;
        (checked.outcome, login)
    }

    async fn run(&self, vendor: &str, stopping: &CancellationToken) -> (Checked, LoginState) {
        let Some(adapter) = self.adapters.get(vendor) else { return (Checked::failed(CheckOutcome::Failed), LoginState::Unknown) };
        let (home, began) = (AccountHome::default(), self.registry.begin_check());
        let cancel = stopping.child_token();
        let mut probe = adapter.probe(&home, &cancel);
        let probed = tokio::time::timeout(CHECK_LIMIT, &mut probe).await;
        if probed.is_err() {
            // Killed and awaited, not dropped.
            cancel.cancel();
            let _ = probe.await;
        }
        if stopping.is_cancelled() {
            return (Checked::failed(CheckOutcome::Failed), LoginState::Unknown);
        }
        let code = match probed {
            Ok(Ok(probe)) => {
                self.registry.observe_login(vendor, "", began, probe.login);
                let login = probe.login;
                let checked = Checked { outcome: CheckOutcome::Ok, probe: Some(probe) };
                self.keep(vendor, checked.clone());
                return (checked, login);
            }
            Ok(Err(error)) => error.code(),
            Err(_) => Code::DeadlineExceeded,
        };
        if code == Code::NotFound {
            self.registry.observe_cli_missing(vendor, began);
            self.keep(vendor, Checked::failed(CheckOutcome::NotInstalled));
            return (Checked::failed(CheckOutcome::NotInstalled), LoginState::Unknown);
        }
        let outcome = if code == Code::DeadlineExceeded { CheckOutcome::TimedOut } else { CheckOutcome::Failed };
        self.keep(vendor, Checked::failed(outcome));
        self.registry.observe_check_failed(vendor, began, outcome);
        self.logger.log(LogLevel::Warn, &format!("vendor check failed: {vendor}: {code}"));
        (Checked::failed(outcome), LoginState::Unknown)
    }
}
