//! The redacted views of stored items, so that a rows read decrypts only what changed, and the
//! verdicts on the images a session shows. The port of `internal/app/transcript_view_cache.go`
//! and `transcript_image_verdicts.go`.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use super::content::View;

const VIEW_ENTRIES: usize = 8192;
const VIEW_BYTES: usize = 48 << 20;
const SHOWN_KEPT: usize = 512;
const DENIED_KEPT: usize = 64;
const DENY_TTL: Duration = Duration::from_secs(60);
const SESSIONS_KEPT: usize = 256;

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct ViewKey {
    pub(super) session: String,
    pub(super) item: String,
    pub(super) revision: i64,
}

struct Kept {
    view: View,
    generation: u64,
    used: u64,
    size: usize,
}

#[derive(Default)]
struct Views {
    by_key: HashMap<ViewKey, Kept>,
    /// Oldest use first.
    order: BTreeMap<u64, ViewKey>,
    clock: u64,
    bytes: usize,
    /// Moves whenever views are dropped: a view decoded before that is not kept.
    epoch: u64,
}

impl Views {
    fn remove(&mut self, key: &ViewKey) {
        if let Some(kept) = self.by_key.remove(key) {
            self.order.remove(&kept.used);
            self.bytes -= kept.size;
        }
    }
}

#[derive(Default)]
pub(super) struct ViewCache {
    views: Mutex<Views>,
}

impl ViewCache {
    fn views(&self) -> MutexGuard<'_, Views> {
        self.views.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The kept view, or the epoch to give to [`ViewCache::put`].
    pub(super) fn get(&self, key: &ViewKey, generation: u64) -> Result<View, u64> {
        let mut views = self.views();
        views.clock += 1;
        let (now, epoch) = (views.clock, views.epoch);
        let Views { by_key, order, .. } = &mut *views;
        match by_key.get_mut(key) {
            Some(kept) if kept.generation == generation => {
                order.remove(&kept.used);
                kept.used = now;
                order.insert(now, key.clone());
                Ok(kept.view.clone())
            }
            Some(_) => {
                views.remove(key);
                Err(epoch)
            }
            None => Err(epoch),
        }
    }

    pub(super) fn put(&self, key: ViewKey, generation: u64, epoch: u64, view: &View) {
        let mut views = self.views();
        if epoch != views.epoch {
            return;
        }
        views.remove(&key);
        views.clock += 1;
        let (used, size) = (views.clock, view.size());
        views.bytes += size;
        views.order.insert(used, key.clone());
        views.by_key.insert(key, Kept { view: view.clone(), generation, used, size });
        while views.by_key.len() > VIEW_ENTRIES || views.bytes > VIEW_BYTES {
            let Some(oldest) = views.order.values().next().cloned() else { break };
            views.remove(&oldest);
        }
    }

    pub(super) fn clear(&self) {
        let mut views = self.views();
        *views = Views { epoch: views.epoch + 1, ..Views::default() };
    }

    pub(super) fn drop_session(&self, session: &str) {
        let mut views = self.views();
        views.epoch += 1;
        let gone: Vec<ViewKey> = views.by_key.keys().filter(|key| key.session == session).cloned().collect();
        gone.iter().for_each(|key| views.remove(key));
    }
}

/// What is known about the addresses of one session.
#[derive(Default)]
struct Known {
    /// Most recently used first.
    shown: VecDeque<String>,
    denied: HashMap<String, SystemTime>,
}

/// Whether a session shows an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    Shown,
    Denied,
    Unknown,
}

#[derive(Default)]
struct Sessions {
    by_id: HashMap<String, Known>,
    /// Most recently used first.
    order: VecDeque<String>,
}

#[derive(Default)]
pub(super) struct Verdicts {
    sessions: Mutex<Sessions>,
}

impl Verdicts {
    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn lookup(&self, session: &str, src: &str, now: SystemTime) -> Verdict {
        let mut sessions = self.sessions();
        let Some(known) = sessions.by_id.get_mut(session) else { return Verdict::Unknown };
        if let Some(at) = known.shown.iter().position(|shown| shown == src) {
            if let Some(shown) = known.shown.remove(at) {
                known.shown.push_front(shown);
            }
            return Verdict::Shown;
        }
        match known.denied.get(src) {
            Some(until) if now < *until => Verdict::Denied,
            Some(_) => {
                known.denied.remove(src);
                Verdict::Unknown
            }
            None => Verdict::Unknown,
        }
    }

    fn with(&self, session: &str, change: impl FnOnce(&mut Known)) {
        let mut sessions = self.sessions();
        if let Some(at) = sessions.order.iter().position(|id| id == session) {
            sessions.order.remove(at);
        }
        sessions.order.push_front(session.to_owned());
        change(sessions.by_id.entry(session.to_owned()).or_default());
        while sessions.by_id.len() > SESSIONS_KEPT {
            let Some(oldest) = sessions.order.pop_back() else { break };
            sessions.by_id.remove(&oldest);
        }
    }

    pub(super) fn record_shown(&self, session: &str, src: &str) {
        self.with(session, |known| {
            known.denied.remove(src);
            if let Some(at) = known.shown.iter().position(|shown| shown == src) {
                known.shown.remove(at);
            }
            known.shown.push_front(src.to_owned());
            known.shown.truncate(SHOWN_KEPT);
        });
    }

    pub(super) fn record_denied(&self, session: &str, src: &str, now: SystemTime) {
        self.with(session, |known| {
            if known.denied.len() >= DENIED_KEPT {
                known.denied.retain(|_, until| now < *until);
            }
            if known.denied.len() < DENIED_KEPT {
                known.denied.insert(src.to_owned(), now + DENY_TTL);
            }
        });
    }

    pub(super) fn drop_session(&self, session: &str) {
        let mut sessions = self.sessions();
        sessions.by_id.remove(session);
        sessions.order.retain(|id| id != session);
    }
}
