//! Bounded retained cell storage and non-reentrant per-session + global byte quotas
//! for `FetchCell` (Rule 7, DB-14, PR #780 item 7).

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use crate::pg::value::DbValueKind;
use crate::session::types::CellData;

/// Maximum bytes retained for a single cell (16 MiB).
pub const MAX_FETCH_CELL_BYTES: usize = 16 << 20;
/// Maximum retained cell bytes per session (64 MiB).
pub const MAX_SESSION_CELL_BYTES: usize = 64 << 20;
/// Maximum retained cell bytes across all sessions in a `Database` (256 MiB).
pub const MAX_SERVICE_CELL_BYTES: usize = 256 << 20;

/// Global byte budget shared by all sessions of a [`crate::Database`].
pub(crate) struct CellBudget {
    limit: usize,
    used: Mutex<usize>,
}

impl CellBudget {
    pub(crate) fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self { limit, used: Mutex::new(0) })
    }

    pub(crate) fn try_reserve(&self, n: usize) -> bool {
        if n == 0 {
            return true;
        }
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(next) = used.checked_add(n) else { return false };
        if next > self.limit {
            return false;
        }
        *used = next;
        true
    }

    pub(crate) fn release(&self, n: usize) {
        if n == 0 {
            return;
        }
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        *used = used.saturating_sub(n);
    }

    #[cfg(test)]
    pub(crate) fn in_use(&self) -> usize {
        *self.used.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Per-session quota layered in front of [`CellBudget`]. Held by [`RetainedCell`] so `Drop`
/// never re-enters `CellStore`'s mutex.
pub(crate) struct SessionQuota {
    limit: usize,
    used: Mutex<usize>,
    global: Arc<CellBudget>,
}

impl SessionQuota {
    pub(crate) fn new(limit: usize, global: Arc<CellBudget>) -> Arc<Self> {
        Arc::new(Self { limit, used: Mutex::new(0), global })
    }

    pub(crate) fn try_reserve(&self, n: usize) -> bool {
        if n == 0 {
            return true;
        }
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(next) = used.checked_add(n) else { return false };
        if next > self.limit {
            return false;
        }
        if !self.global.try_reserve(n) {
            return false;
        }
        *used = next;
        true
    }

    pub(crate) fn release(&self, n: usize) {
        if n == 0 {
            return;
        }
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        *used = used.saturating_sub(n);
        self.global.release(n);
    }

    #[cfg(test)]
    pub(crate) fn used(&self) -> usize {
        *self.used.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One retained truncated cell whose `Drop` returns its reserved bytes to [`SessionQuota`].
pub(crate) struct RetainedCell {
    pub(crate) kind: DbValueKind,
    pub(crate) data: Vec<u8>,
    pub(crate) length: i64,
    pub(crate) truncated: bool,
    reserved: usize,
    quota: Arc<SessionQuota>,
}

impl fmt::Debug for RetainedCell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RetainedCell")
            .field("kind", &self.kind)
            .field("data_len", &self.data.len())
            .field("length", &self.length)
            .field("truncated", &self.truncated)
            .finish_non_exhaustive()
    }
}

impl RetainedCell {
    pub(crate) fn new(kind: DbValueKind, data: Vec<u8>, length: i64, truncated: bool, reserved: usize, quota: Arc<SessionQuota>) -> Self {
        Self { kind, data, length, truncated, reserved, quota }
    }
}

impl Drop for RetainedCell {
    fn drop(&mut self) {
        self.quota.release(self.reserved);
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
pub(crate) struct CellKey {
    pub(crate) query_id: String,
    pub(crate) result_index: u32,
    pub(crate) row: u64,
    pub(crate) column: u32,
}

/// Per-session FIFO-evicting store of truncated cells from the latest run.
/// `staging` holds cells of the current in-flight page so newer rows can evict older rows within
/// the same page while remaining invisible to `FetchCell` until committed.
pub(crate) struct CellStore {
    quota: Arc<SessionQuota>,
    entries: HashMap<CellKey, RetainedCell>,
    order: VecDeque<CellKey>,
    staging: VecDeque<(CellKey, RetainedCell)>,
}

impl CellStore {
    pub(crate) fn new(global: Arc<CellBudget>) -> Self {
        Self {
            quota: SessionQuota::new(MAX_SESSION_CELL_BYTES, global),
            entries: HashMap::new(),
            order: VecDeque::new(),
            staging: VecDeque::new(),
        }
    }

    pub(crate) fn quota(&self) -> Arc<SessionQuota> {
        Arc::clone(&self.quota)
    }

    /// Reserves `n` bytes against both the 64 MiB session quota and the 256 MiB service budget,
    /// evicting oldest committed entries (then oldest staged entries) before failing.
    pub(crate) fn reserve_bytes(&mut self, n: usize) -> bool {
        if n > self.quota.limit {
            return false;
        }
        loop {
            if self.quota.try_reserve(n) {
                return true;
            }
            if !self.evict_one() {
                return false;
            }
        }
    }

    fn evict_one(&mut self) -> bool {
        while let Some(oldest) = self.order.pop_front() {
            if self.entries.remove(&oldest).is_some() {
                return true;
            }
        }
        self.staging.pop_front().is_some()
    }

    /// Inserts a cell directly into committed storage (used by non-cursor statements).
    pub(crate) fn insert(&mut self, key: CellKey, cell: RetainedCell) {
        if self.entries.insert(key.clone(), cell).is_none() {
            self.order.push_back(key);
        }
    }

    /// Stages a cell for the current page so later rows in the same page may evict it.
    pub(crate) fn push_staging(&mut self, key: CellKey, cell: RetainedCell) {
        self.staging.push_back((key, cell));
    }

    /// Publishes staged cells whose `row < row_limit` into `entries` (called when a page is handed out).
    pub(crate) fn commit_staging_before(&mut self, query_id: &str, result_index: u32, row_limit: u64) {
        let mut keep = VecDeque::new();
        while let Some((key, cell)) = self.staging.pop_front() {
            if key.query_id == query_id && key.result_index == result_index && key.row < row_limit {
                self.insert(key, cell);
            } else {
                keep.push_back((key, cell));
            }
        }
        self.staging = keep;
    }

    /// Drops staged cells without publishing them (returns their budget immediately).
    pub(crate) fn clear_staging(&mut self) {
        self.staging.clear();
    }

    pub(crate) fn get(&self, key: &CellKey) -> Option<CellData> {
        let e = self.entries.get(key)?;
        Some(CellData { kind: e.kind, data: e.data.clone(), length: e.length, truncated: e.truncated })
    }

    pub(crate) fn clear(&mut self) {
        self.staging.clear();
        self.entries.clear();
        self.order.clear();
    }

    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.quota.used()
    }
}
