//! The `quota` topic: the accounts, one event for each change, and one when the reset that blocked
//! an account passes. The port of the publishing half of `internal/app/accounts_service.go`.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_vendor_contract::{next_quota_reset, Accounts, DEFAULT_ACCOUNT_ID};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::view::{go_json, snapshot, View};
use crate::config::LogLevel;
use crate::events::{Event, EventHub};
use crate::log::HostLogger;

const TOPIC: &str = "quota";
const TOPIC_RING: usize = 64;

struct Publisher {
    hub: Weak<EventHub>,
    registry: Weak<Accounts>,
    logger: Arc<HostLogger>,
    /// Held while an account is read and published, so that the last event of one is never older
    /// than the registry. The vendors that were blocked when last published.
    blocked: Mutex<HashSet<String>>,
    changed: Notify,
}

impl Publisher {
    fn publish(&self, vendor: &str, id: &str) {
        let (Some(hub), Some(registry)) = (self.hub.upgrade(), self.registry.upgrade()) else { return };
        let mut blocked = self.blocked.lock().unwrap_or_else(PoisonError::into_inner);
        // Before the account is read: a reset that passes in between then leaves the vendor
        // marked and an open account published, not the reverse, which nothing would correct.
        if registry.quota_allows(vendor) {
            blocked.remove(vendor);
        } else {
            blocked.insert(vendor.to_owned());
        }
        let Some(account) = registry.account(vendor, id) else { return };
        let view = View::of(&account);
        let Ok(payload) = go_json(&view) else { return };
        let key = if account.id == DEFAULT_ACCOUNT_ID { account.vendor.clone() } else { format!("{vendor}:{}", account.id) };
        match hub.publish(TOPIC, Event::new("quota.account_changed", payload).latest_for_key(&key)) {
            Ok(()) => self.logger.log(LogLevel::Info, &format!("vendor quota changed: {vendor} {}", account.state.as_str())),
            Err(error) => self.logger.log(LogLevel::Warn, &format!("publish a quota event: {}", error.code())),
        }
    }

    fn reopen(&self) {
        let Some(registry) = self.registry.upgrade() else { return };
        for account in registry.snapshot() {
            let was = self.blocked.lock().unwrap_or_else(PoisonError::into_inner).contains(&account.vendor);
            if was && registry.quota_allows(&account.vendor) {
                self.publish(&account.vendor, &account.id);
            }
        }
    }

    /// Sleeps until the next reset; with none, until a change brings one.
    async fn run(&self, clock: Arc<dyn Clock>, stop: CancellationToken) {
        loop {
            // Read before the reopening, so that a reset that passes in between is still waited
            // for: once passed, it is no longer a next one.
            let now = clock.now();
            self.reopen();
            let Some(registry) = self.registry.upgrade() else { return };
            let wait = next_quota_reset(&registry.snapshot(), now).and_then(|at| at.duration_since(now).ok());
            drop(registry);
            let reset = async {
                match wait {
                    Some(wait) => tokio::time::sleep(wait).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = stop.cancelled() => return,
                () = self.changed.notified() => {}
                () = reset => {}
            }
        }
    }
}

/// Registers the topic and publishes every change of `registry` on it.
pub(super) fn open(
    hub: &Arc<EventHub>,
    registry: &Arc<Accounts>,
    logger: &Arc<HostLogger>,
    clock: Arc<dyn Clock>,
    tasks: &TaskTracker,
    stop: CancellationToken,
) -> Result<(), Error> {
    let read = Arc::downgrade(registry);
    hub.register_ephemeral(TOPIC, TOPIC_RING, move || {
        let registry = read.upgrade().ok_or_else(|| Error::new(Code::Internal, "the account registry is gone"))?;
        snapshot(&registry.snapshot())
    })?;
    let publisher = Arc::new(Publisher {
        hub: Arc::downgrade(hub),
        registry: Arc::downgrade(registry),
        logger: Arc::clone(logger),
        blocked: Mutex::default(),
        changed: Notify::new(),
    });
    let observed = Arc::clone(&publisher);
    registry.set_on_change(move |account| {
        observed.publish(&account.vendor, &account.id);
        observed.changed.notify_one();
    });
    tasks.spawn(async move { publisher.run(clock, stop).await });
    Ok(())
}
