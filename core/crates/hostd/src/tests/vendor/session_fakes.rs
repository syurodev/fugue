//! The memory of the session tool tests: its workspaces, its news and its limits.

use fugue_memory::{EventSink, Limits, Memory, Opening, Parts, Scanner, WorkspaceFiles, Workspaces, WrittenEvent};
use tokio::sync::Notify;

use super::*;

/// Workspaces whose anchored files can be held back: the first opening after [`Held::arm`] waits.
#[derive(Default)]
pub(super) struct Held {
    armed: AtomicBool,
    pub(super) entered: Notify,
    pub(super) release: Notify,
}

impl Held {
    pub(super) fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }
}

impl Workspaces for Held {
    fn open<'a>(&'a self, _: &'a str) -> Opening<'a> {
        Box::pin(async {
            if self.armed.swap(false, Ordering::SeqCst) {
                self.entered.notify_one();
                self.release.notified().await;
            }
            Ok(Box::new(Files) as Box<dyn WorkspaceFiles>)
        })
    }
}

struct Files;

impl WorkspaceFiles for Files {
    fn name(&self) -> &str {
        "w"
    }

    fn hash(&self, _: &str, _: &str) -> Result<String, fugue_platform::errcode::Error> {
        Ok("0".repeat(64))
    }
}

/// Locks the vault, once armed, on the news of a write: right after its commit.
#[derive(Default)]
pub(super) struct LocksOnWrite(pub(super) std::sync::Mutex<Option<Vault>>);

impl EventSink for LocksOnWrite {
    fn written(&self, _: &WrittenEvent) {
        if let Some(vault) = self.0.lock().unwrap().take() {
            vault.lock();
        }
    }
}

pub(super) fn memory_with(data: &Data, workspaces: Arc<dyn Workspaces>, events: Arc<dyn EventSink>, limits: Limits) -> Memory {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ids: Arc<dyn IdGenerator> = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    let store = Arc::clone(&data.store);
    Memory::new(Parts { store, clock, ids, scanner: Arc::new(Scanner), workspaces, events, limits })
}

pub(super) fn memory_of(data: &Data) -> Memory {
    memory_with(data, Arc::new(Held::default()), Arc::new(LocksOnWrite::default()), Limits::default())
}
