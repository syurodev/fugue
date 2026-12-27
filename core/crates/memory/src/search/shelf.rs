//! The indexes of session searches that are kept, at most [`MAX_KEPT`] and in bounded memory.
//! They go when the vault locks, and one nobody used for [`IDLE`] goes too.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, RandomState};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use tokio::time::Instant;

use super::corpus::Corpus;

pub(super) const MAX_KEPT: usize = 4;
/// The database pages of all kept indexes together: their real memory then stays under about
/// 100 MiB. The one used last stays whatever its size; the largest a workspace can make is below.
pub(super) const MAX_KEPT_BYTES: usize = 80 << 20;
pub(super) const IDLE: Duration = Duration::from_secs(10 * 60);
const SWEEP: Duration = Duration::from_secs(60);

struct Kept {
    corpus: Corpus,
    used: Instant,
}

#[derive(Default)]
struct Shelf {
    /// How often everything was dropped.
    forgotten: u64,
    /// The one used last is last.
    kept: Vec<Kept>,
    /// Whether a task looks for idle ones.
    sweeping: bool,
    /// Who holds the turn of a workspace searches it; the others wait.
    turns: HashMap<String, Arc<tokio::sync::Mutex<()>>>,
}

#[derive(Default)]
struct Inner {
    /// Makes the marks of entries, the same for every index of this shelf.
    keys: RandomState,
    shelf: Mutex<Shelf>,
}

impl Inner {
    fn shelf(&self) -> MutexGuard<'_, Shelf> {
        self.shelf.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drops the idle ones. Whether any is left: else nothing is to be looked for.
    fn sweep(&self) -> bool {
        let (idle, left) = {
            let mut shelf = self.shelf();
            let all = std::mem::take(&mut shelf.kept);
            let (idle, kept): (Vec<Kept>, Vec<Kept>) = all.into_iter().partition(|kept| kept.used.elapsed() >= IDLE);
            shelf.kept = kept;
            shelf.sweeping = !shelf.kept.is_empty();
            (idle, shelf.sweeping)
        };
        drop(idle);
        left
    }
}

/// The indexes kept between searches. A clone is the same shelf.
#[derive(Clone, Default)]
pub struct MaskedIndexes(Arc<Inner>);

impl MaskedIndexes {
    /// Drops every index, and what a search that runs now would keep.
    pub fn forget(&self) {
        let kept = {
            let mut shelf = self.0.shelf();
            shelf.forgotten += 1;
            std::mem::take(&mut shelf.kept)
        };
        drop(kept);
    }

    /// How many indexes are kept.
    pub fn count(&self) -> usize {
        self.0.shelf().kept.len()
    }

    /// How many entries were taken out of the kept index of `workspace_id` since it was made.
    #[cfg(test)]
    pub(crate) fn taken_out(&self, workspace_id: &str) -> usize {
        let shelf = self.0.shelf();
        shelf.kept.iter().find(|kept| kept.corpus.workspace_id == workspace_id).map_or(0, |kept| kept.corpus.removed())
    }

    /// Breaks the kept index of `workspace_id`: its next use fails.
    #[cfg(test)]
    pub(crate) fn damage(&self, workspace_id: &str) {
        let mut shelf = self.0.shelf();
        let kept = shelf.kept.iter_mut().find(|kept| kept.corpus.workspace_id == workspace_id);
        let conn = kept.map(|kept| kept.corpus.conn()).unwrap_or_else(|| panic!("no index of {workspace_id}"));
        conn.execute("DROP TABLE workspace_memory_fts_trigram", []).unwrap_or_else(|err| panic!("damage: {err}"));
    }

    pub(super) fn mark(&self, what: &impl Hash) -> u64 {
        self.0.keys.hash_one(what)
    }

    /// The turn of the searches of `workspace_id`: its index is filled by one at a time. Who
    /// takes and keeps an index holds it.
    pub(crate) fn turn(&self, workspace_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut shelf = self.0.shelf();
        shelf.turns.retain(|_, turn| Arc::strong_count(turn) > 1);
        Arc::clone(shelf.turns.entry(workspace_id.to_owned()).or_default())
    }

    /// How often everything was dropped: what a read admitted at this count keeps stays off the
    /// shelf once it is dropped again ([`crate::Memory::admitted`]).
    pub fn forgotten(&self) -> u64 {
        self.0.shelf().forgotten
    }

    pub(super) fn take(&self, workspace_id: &str) -> Option<Corpus> {
        let mut shelf = self.0.shelf();
        let at = shelf.kept.iter().position(|kept| kept.corpus.workspace_id == workspace_id)?;
        Some(shelf.kept.remove(at).corpus)
    }

    /// Keeps `corpus`, unless everything was dropped since `forgotten` was read, and has a task
    /// drop the idle ones while any is kept.
    pub(super) fn keep(&self, forgotten: u64, corpus: Corpus) {
        let mut dropped = Vec::new();
        {
            let mut shelf = self.0.shelf();
            if shelf.forgotten != forgotten {
                return;
            }
            shelf.kept.push(Kept { corpus, used: Instant::now() });
            let bytes = |shelf: &Shelf| shelf.kept.iter().map(|kept| kept.corpus.bytes).sum::<usize>();
            while shelf.kept.len() > 1 && (shelf.kept.len() > MAX_KEPT || bytes(&shelf) > MAX_KEPT_BYTES) {
                dropped.push(shelf.kept.remove(0));
            }
        }
        drop(dropped);
        self.sweep_later();
    }

    /// Here, and not where the search is awaited: a search whose caller is gone still keeps its
    /// index.
    fn sweep_later(&self) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        if !std::mem::replace(&mut self.0.shelf().sweeping, true) {
            // Weak: the task does not keep what it looks after.
            runtime.spawn(sweep(Arc::downgrade(&self.0)));
        }
    }
}

async fn sweep(shelf: Weak<Inner>) {
    loop {
        tokio::time::sleep(SWEEP).await;
        if !shelf.upgrade().is_some_and(|shelf| shelf.sweep()) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::corpus::tests::{marked, tables};

    /// An index of `workspace_id` that holds `rows` entries.
    fn corpus(workspace_id: &str, rows: usize) -> Corpus {
        let mut corpus = Corpus::new(&tables(), workspace_id.to_owned()).unwrap();
        corpus.bring_to(&marked(0, rows, 1), || false).unwrap();
        corpus
    }

    #[test]
    fn the_shelf_keeps_the_last_used_and_nothing_across_a_forget() {
        let indexes = MaskedIndexes::default();
        let start = indexes.forgotten();
        for n in 0..=MAX_KEPT {
            indexes.keep(start, corpus(&format!("ws{n}"), 1));
        }
        assert_eq!(indexes.count(), MAX_KEPT);
        assert!(indexes.take("ws0").is_none() && indexes.take("ws1").is_some());
        // What a search took before a forget is not put back after it.
        let taken = indexes.take("ws2").unwrap();
        indexes.forget();
        indexes.keep(start, taken);
        assert_eq!(indexes.count(), 0);
        indexes.keep(indexes.forgotten(), corpus("ws", 1));
        assert_eq!(indexes.count(), 1);
    }

    #[test]
    fn the_kept_indexes_stay_in_their_memory() {
        let indexes = MaskedIndexes::default();
        let of = |workspace_id: &str, bytes: usize| {
            let mut corpus = corpus(workspace_id, 1);
            corpus.bytes = bytes;
            corpus
        };
        for (workspace_id, bytes) in [("a", MAX_KEPT_BYTES / 2), ("b", MAX_KEPT_BYTES / 2)] {
            indexes.keep(0, of(workspace_id, bytes));
        }
        assert_eq!(indexes.count(), 2);
        indexes.keep(0, of("c", 1));
        assert!(indexes.take("a").is_none() && indexes.count() == 2);
        // One larger than all may hold together stays, alone.
        indexes.keep(0, of("large", MAX_KEPT_BYTES + 1));
        assert_eq!(indexes.count(), 1);
        assert!(indexes.take("large").is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn an_index_nobody_used_for_long_goes() {
        let indexes = MaskedIndexes::default();
        indexes.keep(0, corpus("idle", 1));
        tokio::time::sleep(IDLE / 2).await;
        indexes.keep(0, corpus("used", 1));
        tokio::time::sleep(IDLE / 2 + SWEEP).await;
        assert!(indexes.take("idle").is_none());
        assert_eq!(indexes.count(), 1);
        tokio::time::sleep(IDLE).await;
        assert_eq!(indexes.count(), 0);
        // The task ended with the last one, and another is started for the next.
        assert!(!indexes.0.shelf().sweeping);
        indexes.keep(0, corpus("again", 1));
        tokio::time::sleep(IDLE + SWEEP).await;
        assert_eq!(indexes.count(), 0);
    }
}
