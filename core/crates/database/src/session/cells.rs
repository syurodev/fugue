//! Bounded retained cell storage and shared byte budget for `FetchCell` (Rule 7, DB-14).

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

/// One retained truncated cell whose `Drop` returns its reserved bytes to [`CellBudget`].
pub(crate) struct RetainedCell {
    pub(crate) kind: DbValueKind,
    pub(crate) data: Vec<u8>,
    pub(crate) length: i64,
    pub(crate) truncated: bool,
    reserved: usize,
    budget: Arc<CellBudget>,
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
    pub(crate) fn new(kind: DbValueKind, data: Vec<u8>, length: i64, truncated: bool, reserved: usize, budget: Arc<CellBudget>) -> Self {
        Self { kind, data, length, truncated, reserved, budget }
    }

    pub(crate) fn reserved(&self) -> usize {
        self.reserved
    }
}

impl Drop for RetainedCell {
    fn drop(&mut self) {
        self.budget.release(self.reserved);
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
pub(crate) struct CellStore {
    limit: usize,
    entries: HashMap<CellKey, RetainedCell>,
    order: VecDeque<CellKey>,
    bytes: usize,
}

impl CellStore {
    pub(crate) fn new() -> Self {
        Self { limit: MAX_SESSION_CELL_BYTES, entries: HashMap::new(), order: VecDeque::new(), bytes: 0 }
    }

    pub(crate) fn insert(&mut self, key: CellKey, cell: RetainedCell) {
        let size = cell.reserved();
        if size > self.limit {
            // Too large for the session store; dropping returns budget immediately.
            return;
        }
        if let Some(old) = self.entries.insert(key.clone(), cell) {
            self.bytes = self.bytes.saturating_sub(old.reserved());
        } else {
            self.order.push_back(key);
        }
        self.bytes = self.bytes.saturating_add(size);
        while self.bytes > self.limit {
            let Some(oldest) = self.order.pop_front() else { break };
            if let Some(evicted) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(evicted.reserved());
            }
        }
    }

    pub(crate) fn get(&self, key: &CellKey) -> Option<CellData> {
        let e = self.entries.get(key)?;
        Some(CellData { kind: e.kind, data: e.data.clone(), length: e.length, truncated: e.truncated })
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }

    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }
}
