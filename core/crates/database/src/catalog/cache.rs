//! Bounded in-memory catalog cache keyed by `(connection, database, schema)`.
//!
//! Enforces entry (512), total byte (64 MiB), per-item byte (8 MiB), and per-schema table
//! (1,024) limits, plus epoch tracking so reads started before an invalidation never store.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::model::{
    ObjectKind, ObjectList, SchemaList, TableDescription, Warning, MAX_CACHED_ITEM_BYTES, MAX_CACHED_TABLES, MAX_CATALOG_CACHE_BYTES,
    MAX_CATALOG_CACHE_ENTRIES,
};

#[derive(Clone)]
pub(crate) struct ColumnRef {
    pub(crate) table: Vec<u8>,
    pub(crate) kind: ObjectKind,
    /// `None` represents a table or view with zero columns.
    pub(crate) column: Option<Vec<u8>>,
    pub(crate) col_type: String,
}

#[derive(Default)]
pub(crate) struct CachedColumns {
    pub(crate) refs: Vec<ColumnRef>,
    pub(crate) warnings: Vec<Warning>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct CatalogKey {
    pub(crate) conn: String,
    pub(crate) database: String,
    pub(crate) schema: String,
}

impl CatalogKey {
    pub(crate) fn new(conn: &str, database: &str, schema: &str) -> Self {
        Self { conn: conn.to_owned(), database: database.to_owned(), schema: schema.to_owned() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CacheEpoch {
    global: u64,
    conn: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct StoreStamp {
    pub(crate) gen: u64,
    pub(crate) rev: i64,
    pub(crate) epoch: CacheEpoch,
}

pub(crate) struct CatalogEntry {
    gen: u64,
    rev: i64,
    size: usize,
    tables_size: usize,
    pub(crate) schemas: Option<Arc<SchemaList>>,
    pub(crate) objects: Option<Arc<ObjectList>>,
    pub(crate) columns: Option<Arc<CachedColumns>>,
    pub(crate) tables: HashMap<String, Arc<TableDescription>>,
}

impl CatalogEntry {
    fn reset_tables(&mut self) {
        self.size = self.size.saturating_sub(self.tables_size);
        self.tables.clear();
        self.tables_size = 0;
    }
}

struct CacheInner {
    entries: HashMap<CatalogKey, CatalogEntry>,
    bytes: usize,
    max_bytes: usize,
    max_item: usize,
    max_entries: usize,
    max_tables: usize,
    epochs: HashMap<String, u64>,
    global: u64,
}

impl CacheInner {
    fn drop_key(&mut self, key: &CatalogKey) {
        if let Some(entry) = self.entries.remove(key) {
            self.bytes = self.bytes.saturating_sub(entry.size);
        }
    }

    fn evict_other(&mut self, keep: &CatalogKey) -> bool {
        let victim = self.entries.keys().find(|&k| k != keep).cloned();
        if let Some(k) = victim {
            self.drop_key(&k);
            true
        } else {
            false
        }
    }
}

pub(crate) struct CatalogCache {
    inner: Mutex<CacheInner>,
    #[cfg(test)]
    after_get: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Default for CatalogCache {
    fn default() -> Self {
        Self::with_limits(MAX_CATALOG_CACHE_ENTRIES, MAX_CATALOG_CACHE_BYTES, MAX_CACHED_ITEM_BYTES, MAX_CACHED_TABLES)
    }
}

impl CatalogCache {
    pub(crate) fn with_limits(max_entries: usize, max_bytes: usize, max_item: usize, max_tables: usize) -> Self {
        Self {
            inner: Mutex::new(CacheInner {
                entries: HashMap::new(),
                bytes: 0,
                max_bytes,
                max_item,
                max_entries,
                max_tables,
                epochs: HashMap::new(),
                global: 0,
            }),
            #[cfg(test)]
            after_get: Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub(crate) fn set_after_get(&self, hook: impl FnOnce() + Send + 'static) {
        *self.after_get.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(hook));
    }

    #[cfg(test)]
    pub(crate) fn run_after_get(&self) {
        let hook = self.after_get.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Captures the invalidation epoch for `conn` before reading settings or querying the server.
    pub(crate) fn epoch(&self, conn: &str) -> CacheEpoch {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        CacheEpoch { global: inner.global, conn: inner.epochs.get(conn).copied().unwrap_or(0) }
    }

    /// Reads from a live entry matching pool `gen` and record `rev`. Drops stale entries on hit.
    pub(crate) fn read<R>(&self, key: &CatalogKey, gen: u64, rev: i64, get: impl FnOnce(&CatalogEntry) -> Option<R>) -> Option<R> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let stale = inner.entries.get(key).is_some_and(|e| e.gen != gen || e.rev != rev);
        if stale {
            inner.drop_key(key);
            return None;
        }
        inner.entries.get(key).and_then(get)
    }

    /// Stores a value into `key` unless `conn` was invalidated since `epoch` was taken or `item`
    /// exceeds the per-item byte cap.
    pub(crate) fn store(
        &self,
        key: CatalogKey,
        gen: u64,
        rev: i64,
        epoch: CacheEpoch,
        item: usize,
        put: impl FnOnce(&mut CatalogEntry, usize) -> bool,
    ) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let cur = CacheEpoch { global: inner.global, conn: inner.epochs.get(&key.conn).copied().unwrap_or(0) };
        if cur != epoch || item > inner.max_item {
            return;
        }
        if inner.entries.get(&key).is_some_and(|e| e.gen != gen || e.rev != rev) {
            inner.drop_key(&key);
        }
        if !inner.entries.contains_key(&key) {
            if inner.entries.len() >= inner.max_entries {
                inner.entries.clear();
                inner.bytes = 0;
            }
            inner.entries.insert(
                key.clone(),
                CatalogEntry { gen, rev, size: 0, tables_size: 0, schemas: None, objects: None, columns: None, tables: HashMap::new() },
            );
        }
        let max_tables = inner.max_tables;
        let (before, after) = {
            let Some(entry) = inner.entries.get_mut(&key) else { return };
            let before = entry.size;
            if put(entry, max_tables) {
                entry.size = entry.size.saturating_add(item);
            }
            (before, entry.size)
        };
        inner.bytes = inner.bytes.saturating_add(after).saturating_sub(before);
        while inner.bytes > inner.max_bytes {
            if inner.entries.is_empty() {
                inner.bytes = 0;
                break;
            }
            if !inner.evict_other(&key) {
                inner.drop_key(&key);
            }
        }
    }

    pub(crate) fn store_table(&self, key: CatalogKey, stamp: StoreStamp, table: &str, size: usize, value: Arc<TableDescription>) {
        self.store(key, stamp.gen, stamp.rev, stamp.epoch, size, |entry, max_tables| {
            if entry.tables.contains_key(table) {
                return false;
            }
            if entry.tables.len() >= max_tables {
                entry.reset_tables();
            }
            entry.tables.insert(table.to_owned(), value);
            entry.tables_size = entry.tables_size.saturating_add(size);
            true
        });
    }

    /// Invalidates cached entries for `conn` and bumps its epoch so in-flight reads do not store.
    /// When `all` is true, drops every entry of `conn`. When `schema` is empty, drops every entry
    /// of `database`. Otherwise drops that schema's entry and the database's schema list.
    pub(crate) fn invalidate(&self, conn: &str, database: &str, schema: &str, all: bool) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let next = inner.epochs.get(conn).copied().unwrap_or(0).wrapping_add(1);
        if inner.epochs.len() > inner.max_entries * 4 {
            inner.global = inner.global.wrapping_add(1);
            inner.epochs.clear();
            inner.epochs.insert(conn.to_owned(), 1);
        } else {
            inner.epochs.insert(conn.to_owned(), next);
        }
        let drop_keys: Vec<CatalogKey> = inner
            .entries
            .keys()
            .filter(|k| {
                k.conn == conn && (all || (k.database == database && (schema.is_empty() || k.schema.is_empty() || k.schema == schema)))
            })
            .cloned()
            .collect();
        for key in drop_keys {
            inner.drop_key(&key);
        }
    }

    /// Drops everything and advances the global epoch (called on vault lock and service close).
    pub(crate) fn clear(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.entries.clear();
        inner.bytes = 0;
        inner.epochs.clear();
        inner.global = inner.global.wrapping_add(1);
    }

    #[cfg(test)]
    pub(crate) fn stats(&self) -> (usize, usize) {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        (inner.entries.len(), inner.bytes)
    }
}
