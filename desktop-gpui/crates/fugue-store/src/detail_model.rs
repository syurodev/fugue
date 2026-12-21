//! Detail state and bounded LRU cache for opened transcript rows (FUG-553).
//!
//! Keeps fetched `TranscriptItemDetail` bodies per item, tracks open/view-mode toggles, handles
//! "not stored yet" (`transcript.item_not_found` / `transcript.item_not_openable`) by retrying once
//! after the next tail read, clears all cached bodies on vault lock or session switch, and enforces
//! entry and byte caps so ES-E01 PSS cannot regress.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use fugue_hostlink::{ItemDetail, RpcFailure, CODE_ITEM_NOT_FOUND, CODE_ITEM_NOT_OPENABLE};

use crate::rows_model::{Change, ItemRec, Read, RowsState, Step};

/// Maximum number of cached detail entries per session.
pub const MAX_DETAIL_ENTRIES: usize = 48;
/// Maximum approximate bytes of cached detail bodies per session.
pub const MAX_DETAIL_BYTES: usize = 16 * 1024 * 1024;

/// State of one item's `TranscriptItemDetail` fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetailState {
    Loading,
    NotStoredYet,
    Loaded(Arc<ItemDetail>),
    Failed,
}

#[derive(Clone, Debug)]
struct CachedDetail {
    state: DetailState,
    bytes: usize,
    full: bool,
    retry_after_tail: bool,
}

/// Bounded per-session cache and view-mode toggles for opened item details.
#[derive(Default)]
pub struct DetailCache {
    entries: HashMap<String, CachedDetail>,
    order: VecDeque<String>,
    inflight: HashMap<String, bool>,
    total_bytes: usize,
    wrap: HashMap<String, bool>,
    raw_table: HashMap<String, bool>,
    mcp_details: HashMap<String, bool>,
}

impl DetailCache {
    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.inflight.clear();
        self.total_bytes = 0;
        self.wrap.clear();
        self.raw_table.clear();
        self.mcp_details.clear();
    }

    pub fn clear_content(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.inflight.clear();
        self.total_bytes = 0;
    }

    pub fn state(&self, item_id: &str) -> Option<&DetailState> {
        self.entries.get(item_id).map(|e| &e.state)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn is_wrapped(&self, item_id: &str) -> bool {
        self.wrap.get(item_id).copied().unwrap_or(false)
    }

    pub fn toggle_wrap(&mut self, item_id: &str) {
        let now = !self.is_wrapped(item_id);
        self.wrap.insert(item_id.to_owned(), now);
    }

    pub fn is_table_raw(&self, item_id: &str) -> bool {
        self.raw_table.get(item_id).copied().unwrap_or(false)
    }

    pub fn toggle_table_raw(&mut self, item_id: &str) {
        let now = !self.is_table_raw(item_id);
        self.raw_table.insert(item_id.to_owned(), now);
    }

    pub fn is_mcp_details_open(&self, item_id: &str) -> bool {
        self.mcp_details.get(item_id).copied().unwrap_or(false)
    }

    pub fn toggle_mcp_details(&mut self, item_id: &str) {
        let now = !self.is_mcp_details_open(item_id);
        self.mcp_details.insert(item_id.to_owned(), now);
    }

    /// Marks `item_id` as loading and returns `true` when the caller should send `Read::Detail`.
    pub(crate) fn request(&mut self, item_id: &str, full: bool, locked: bool) -> bool {
        if locked {
            return false;
        }
        if let Some(&inflight_full) = self.inflight.get(item_id) {
            if inflight_full || !full {
                return false;
            }
        }
        if let Some(entry) = self.entries.get(item_id) {
            match &entry.state {
                DetailState::Loaded(_) if !full || entry.full => {
                    self.touch(item_id);
                    return false;
                }
                DetailState::Loading if !full || entry.full => return false,
                DetailState::NotStoredYet if !full => return false,
                _ => {}
            }
        }
        self.inflight.insert(item_id.to_owned(), full);
        if !matches!(self.entries.get(item_id).map(|e| &e.state), Some(DetailState::Loaded(_))) {
            self.put(item_id, CachedDetail { state: DetailState::Loading, bytes: 0, full, retry_after_tail: false });
        }
        true
    }

    /// Applies an RPC response for `item_id`. Returns `true` when the cached state changed.
    pub(crate) fn on_result(&mut self, item_id: &str, full: bool, result: Result<Box<ItemDetail>, RpcFailure>) -> (bool, bool) {
        self.inflight.remove(item_id);
        match result {
            Ok(detail) if detail.content_locked => {
                self.clear_content();
                let locked = DetailState::Loaded(Arc::from(detail));
                self.put(item_id, CachedDetail { state: locked, bytes: 0, full, retry_after_tail: false });
                (true, true)
            }
            Ok(detail) => {
                let bytes = detail.approx_bytes();
                let arc = Arc::from(detail);
                self.put(item_id, CachedDetail { state: DetailState::Loaded(arc), bytes, full, retry_after_tail: false });
                self.evict();
                (true, false)
            }
            Err(err) if err.code == CODE_ITEM_NOT_FOUND || err.code == CODE_ITEM_NOT_OPENABLE => {
                self.put(item_id, CachedDetail { state: DetailState::NotStoredYet, bytes: 0, full, retry_after_tail: true });
                (true, false)
            }
            Err(_) => {
                self.put(item_id, CachedDetail { state: DetailState::Failed, bytes: 0, full, retry_after_tail: false });
                (true, false)
            }
        }
    }

    /// Returns items in `NotStoredYet` waiting for one retry after a tail read.
    pub(crate) fn take_retries(&mut self) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        for (id, entry) in &mut self.entries {
            if matches!(entry.state, DetailState::NotStoredYet) && entry.retry_after_tail && !self.inflight.contains_key(id) {
                entry.retry_after_tail = false;
                self.inflight.insert(id.clone(), entry.full);
                out.push((id.clone(), entry.full));
            }
        }
        out
    }

    fn put(&mut self, item_id: &str, entry: CachedDetail) {
        self.total_bytes += entry.bytes;
        if let Some(old) = self.entries.insert(item_id.to_owned(), entry) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        self.touch(item_id);
    }

    fn touch(&mut self, item_id: &str) {
        if let Some(pos) = self.order.iter().position(|id| id == item_id) {
            self.order.remove(pos);
        }
        self.order.push_back(item_id.to_owned());
    }

    fn evict(&mut self) {
        while self.entries.len() > MAX_DETAIL_ENTRIES || self.total_bytes > MAX_DETAIL_BYTES {
            let Some(oldest) = self.order.pop_front() else { break };
            if self.inflight.contains_key(&oldest) {
                continue;
            }
            if let Some(removed) = self.entries.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
            }
        }
    }
}

/// The toggle key for a tool row's open/closed state.
pub fn tool_toggle_key(item_id: &str) -> String {
    format!("tool:{item_id}")
}

/// Default-open condition for a tool row (matches Electron `ToolRow.tsx`): failed rows open by default.
pub fn tool_default_open(item: &ItemRec) -> bool {
    item.spec.opens && item.spec.result_danger
}

impl RowsState {
    pub fn detail(&self, item_id: &str) -> Option<&DetailState> {
        self.details.state(item_id)
    }

    pub fn detail_cache(&self) -> &DetailCache {
        &self.details
    }

    pub fn detail_cache_mut(&mut self) -> &mut DetailCache {
        &mut self.details
    }

    pub fn tool_is_open(&self, item_id: &str) -> bool {
        let Some(item) = self.item(item_id) else { return false };
        if !item.spec.opens {
            return false;
        }
        self.is_open(&tool_toggle_key(item_id), tool_default_open(item))
    }

    pub fn request_detail(&mut self, item_id: &str, full: bool) -> Vec<Read> {
        if self.session().is_none() || self.locked() {
            return Vec::new();
        }
        if self.details.request(item_id, full, self.locked()) {
            vec![Read::Detail { item_id: item_id.to_owned(), full }]
        } else {
            Vec::new()
        }
    }

    pub fn on_detail(&mut self, session: &str, item_id: &str, full: bool, result: Result<Box<ItemDetail>, RpcFailure>) -> Step {
        let mut step = Step::default();
        if self.session() != Some(session) {
            return step;
        }
        let locked_response = matches!(&result, Ok(d) if d.content_locked);
        if locked_response {
            self.set_locked(true);
        }
        let (changed, _) = self.details.on_result(item_id, full, result);
        if changed {
            step.change = Change { touched: vec![item_id.to_owned()], ..Change::default() };
        }
        step
    }

    pub(super) fn detail_retries(&mut self) -> Vec<Read> {
        if self.session().is_none() || self.locked() {
            return Vec::new();
        }
        self.details.take_retries().into_iter().map(|(item_id, full)| Read::Detail { item_id, full }).collect()
    }

    /// Automatically requests details for failed tool rows that open by default (matches Electron `ToolRow.tsx`).
    pub(super) fn default_open_detail_reads(&mut self) -> Vec<Read> {
        if self.session().is_none() || self.locked() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let wanted: Vec<String> = self
            .rows()
            .iter()
            .flat_map(crate::rows_apply::names)
            .filter(|id| self.tool_is_open(id))
            .map(str::to_owned)
            .collect();
        for id in wanted {
            if self.details.request(&id, false, self.locked()) {
                out.push(Read::Detail { item_id: id, full: false });
            }
        }
        out
    }

    pub(super) fn clear_details(&mut self) {
        self.details.clear_content();
    }

    #[cfg(test)]
    pub(crate) fn clear_all_details(&mut self) {
        self.details.clear();
    }
}

#[cfg(test)]
#[path = "detail_model_tests.rs"]
mod tests;
