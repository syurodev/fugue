//! The session cap: machine wide and per account, counted over the stored sessions and the ones
//! being started. The port of `vendor_slot.go` and the session part of `scheduler.go`.

use std::collections::HashSet;
use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_vendorstore::Session as Record;

use super::failure::{public, state_refused, Capacity, Failed};
use super::start::stopped;
use super::VendorSessions;

const PER_ACCOUNT: i64 = 6;
const MOST_SESSIONS: u64 = 8;
const RESERVED_MEMORY: u64 = 4 << 30;
const SESSION_MEMORY: u64 = 400 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Account {
    vendor: String,
    account_id: String,
}

impl Account {
    fn of(info: &Record) -> Self {
        let account_id = if info.account_id.is_empty() { "default" } else { &info.account_id };
        Self { vendor: info.vendor.clone(), account_id: account_id.to_owned() }
    }
}

/// One reserved place; dropping it gives it back.
pub(super) struct Slot {
    service: Arc<VendorSessions>,
    session: String,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.service.registry().reserved.remove(&self.session);
    }
}

/// The sessions this much memory can carry.
fn for_memory(total: u64) -> i64 {
    let fit = total.saturating_sub(RESERVED_MEMORY) / SESSION_MEMORY;
    i64::try_from(fit.clamp(1, MOST_SESSIONS)).unwrap_or(1)
}

fn machine_default() -> i64 {
    let memory = std::fs::read_to_string("/proc/meminfo").ok().and_then(|text| {
        let line = text.lines().find_map(|line| line.strip_prefix("MemTotal:"))?;
        line.split_whitespace().next()?.parse::<u64>().ok()
    });
    memory.map_or(for_memory(u64::MAX), |kib| for_memory(kib.saturating_mul(1024)))
}

impl VendorSessions {
    /// The per account and machine wide limits of the host configuration.
    async fn limits(&self) -> Result<(i64, i64), Failed> {
        let workspaces = Arc::clone(&self.workspaces);
        let read = tokio::task::spawn_blocking(move || {
            let host = workspaces.global_config().map(|config| (config.host.per_account_sessions, config.host.max_sessions));
            host.map(|(account, machine)| {
                let account = if account > 0 { account } else { PER_ACCOUNT };
                (account, if machine > 0 { machine } else { machine_default() })
            })
        });
        let limits = read.await.map_err(|_| Failed::new(Code::Internal, "read the host configuration"))?;
        limits.map_err(|err| Failed::new(err.kind.code(), err.message()))
    }

    /// Takes a place for a start or a resume of `info`, before anything is spawned.
    pub(super) async fn reserve(self: &Arc<Self>, info: &Record) -> Result<Slot, Failed> {
        let _one = self.reserving.lock().await;
        let taken = |id: &str| {
            let registry = self.registry();
            registry.closed || registry.live.contains_key(id) || registry.reserved.contains_key(id)
        };
        if taken(&info.id) {
            return Err(state_refused());
        }
        // Taken before the store is read: a start that ends meanwhile gives its place back after
        // its row is written, which this read may miss. None is added while `reserving` is held.
        let reserved = self.registry().reserved.clone();
        let (per_account, machine) = self.limits().await?;
        let sessions = self.transcripts.records().list_sessions().await.map_err(|err| public(&err))?;
        let account = Account::of(info);
        let mut registry = self.registry();
        let mut counted = HashSet::new();
        let (mut total, mut same) = (0, 0);
        for session in sessions.iter().filter(|session| !stopped(&session.state)) {
            counted.insert(session.id.as_str());
            total += 1;
            same += i64::from(Account::of(session) == account);
        }
        for (id, held) in &reserved {
            if !counted.contains(id.as_str()) {
                total += 1;
                same += i64::from(*held == account);
            }
        }
        if total >= machine {
            return Err(Failed::capacity(Capacity { running: total, limit: machine, scope: "machine" }));
        }
        if same >= per_account {
            return Err(Failed::capacity(Capacity { running: same, limit: per_account, scope: "account" }));
        }
        registry.reserved.insert(info.id.clone(), account);
        Ok(Slot { service: Arc::clone(self), session: info.id.clone() })
    }
}
