//! `fugue.transcript.v1.TranscriptService` and the two topics of each vendor session: reads, rows,
//! subagent runs, opened details, the images a message shows, and the live updates. The port of
//! the transcript part of `internal/app`.
//!
//! Protected content is read only while the vault is unlocked, the lock is looked at again before
//! an answer leaves, and every text goes through the [`Masker`].

pub(in crate::services) mod attachment;
mod batch;
mod cache;
mod content;
mod encode;
mod gather;
#[cfg(test)]
#[path = "tests/go_written.rs"]
mod go_written;
mod live;
mod mask;
mod named;
mod originals;
mod plan;
mod read;
mod rows;
mod runs;
mod shell;
mod shown;
mod topics;
mod views;
mod waiting;
mod window;
mod wire;
mod wire_detail;
mod wire_rows;
mod zone;

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::supervise::Supervisor;
use fugue_remoteimage::Fetcher;
use fugue_transcript::{Item, Kind, Metadata, SubagentMetadata, Zone};
use fugue_vault::{Snapshot, State, Vault};
use fugue_vendorstore::{refusal_of, Refusal, StoredItem, VendorStore};
use tokio_util::sync::CancellationToken;

use crate::events::EventHub;
use crate::log::HostLogger;
use originals::Originals;

pub(crate) use batch::{Prepared, Unstored};
pub(crate) use mask::{Masker, Protected};
pub(crate) use named::Names;
pub(crate) use plan::Plan;
pub(crate) use read::routes;
pub(crate) use shell::Shell;

/// The most delta publishers that run at once.
const PUBLISHERS: usize = 1024;

/// Told of every item once its append committed, on the path that stores a session's events: it
/// must not block.
pub(crate) trait Committed: Send + Sync {
    fn committed(&self, session: &str, item: &Item);
}

pub(crate) struct Transcripts {
    store: VendorStore,
    vault: Vault,
    mask: Arc<dyn Masker>,
    images: Fetcher,
    clock: Arc<dyn Clock>,
    zone: Arc<dyn Zone>,
    hub: Arc<EventHub>,
    logger: Arc<HostLogger>,
    views: cache::ViewCache,
    verdicts: cache::Verdicts,
    sessions: Mutex<HashMap<String, Arc<live::SessionLive>>>,
    /// Set by the vault guard before it empties the sessions.
    locked: AtomicBool,
    /// Counts the locks: what a publisher masked before one never lands after it.
    locks: AtomicU64,
    supervisor: Supervisor,
    stop: CancellationToken,
    observer: OnceLock<Weak<dyn Committed>>,
    /// The images of running turns, until the turn ends or the vault locks.
    originals: Originals,
    /// Run once after the bytes of an attachment are read and before they are answered: a test locks the vault there.
    #[cfg(test)]
    before_answer: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// The ports of [`Transcripts::open`].
pub(crate) struct Ports {
    pub(crate) store: VendorStore,
    pub(crate) vault: Vault,
    pub(crate) mask: Arc<dyn Masker>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) hub: Arc<EventHub>,
    pub(crate) logger: Arc<HostLogger>,
}

impl Transcripts {
    /// Registers the lock guard and the topics of every stored session.
    pub(crate) async fn open(ports: Ports) -> Result<Arc<Self>, Error> {
        let Ports { store, vault, mask, clock, hub, logger } = ports;
        let stop = CancellationToken::new();
        let limit = NonZeroUsize::new(PUBLISHERS).unwrap_or(NonZeroUsize::MIN);
        let reports = Arc::clone(&logger);
        let supervisor = Supervisor::new(&stop, limit, move |name, err| {
            reports.log(crate::config::LogLevel::Warn, &format!("{name}: {}", err.code()));
        });
        let service = Arc::new(Self {
            images: Fetcher::new(Arc::clone(&clock))?,
            store,
            vault,
            mask,
            clock,
            zone: Arc::new(zone::Local::system()),
            hub,
            logger,
            views: cache::ViewCache::default(),
            verdicts: cache::Verdicts::default(),
            sessions: Mutex::default(),
            locked: AtomicBool::new(true),
            locks: AtomicU64::new(0),
            supervisor,
            stop,
            observer: OnceLock::new(),
            originals: Originals::default(),
            #[cfg(test)]
            before_answer: Mutex::default(),
        });
        // The guard holds the service weakly: the vault must not keep itself alive through it.
        let guarded: Weak<Self> = Arc::downgrade(&service);
        service.vault.register_lock_guard(move |snapshot| {
            if let Some(service) = guarded.upgrade() {
                service.on_vault(snapshot);
            }
        });
        for session in service.store.list_sessions().await? {
            service.register_session(&session.id)?;
        }
        service.read_values_after_unlocks()?;
        Ok(service)
    }

    /// Reads the protected values as soon as each unlock happens, so that the first read after it
    /// does not wait and what streams is not withheld.
    fn read_values_after_unlocks(&self) -> Result<(), Error> {
        let (mask, logger, mut changes) = (Arc::clone(&self.mask), Arc::clone(&self.logger), self.vault.observe());
        self.supervisor.spawn("transcript.protected-values", move |stop| async move {
            loop {
                if let Err(err) = mask.ready().await {
                    logger.log(crate::config::LogLevel::Warn, &format!("read the protected values: {}", err.code()));
                }
                tokio::select! {
                    () = stop.cancelled() => return Ok(()),
                    alive = changes.changed() => if !alive { return Ok(()) },
                }
            }
        })?;
        Ok(())
    }

    /// The stored subagent items of a session, decrypted, for a resume. One that cannot be read is
    /// left out.
    pub(crate) async fn subagent_items(&self, session: &str, limit: usize) -> Result<Vec<Item>, Error> {
        let stored = self.store.subagent_items(session, limit).await?;
        let resumable: Vec<&StoredItem> =
            stored.iter().filter(|item| !item.metadata.task_id.is_empty() && item.revision >= 1 && !item.payload_id.is_empty()).collect();
        let mut items = Vec::new();
        let mut rest = resumable.as_slice();
        while !rest.is_empty() {
            // A call ends at a payload that cannot be opened: the next one goes on after it.
            let ids = rest.iter().map(|item| item.payload_id.clone()).collect();
            let opened = self.store.open_payloads(session, ids).await?;
            if opened.is_empty() {
                return Err(Error::new(Code::Internal, "the transcript payloads were not read"));
            }
            let (now, later) = rest.split_at(opened.len());
            for (stored, plain) in now.iter().zip(opened) {
                // A locked vault or a purged session opens none of the rest either.
                let ends = plain.as_ref().err().is_some_and(|err| matches!(refusal_of(err), Some(Refusal::VaultLocked | Refusal::Purged)));
                match plain.and_then(|plain| subagent_item(session, stored, plain.reveal())) {
                    Ok(item) => items.push(item),
                    Err(err) => {
                        self.logger.log(crate::config::LogLevel::Warn, &format!("resume: a stored subagent was left out: {}", err.code()));
                    }
                }
                if ends {
                    return Ok(items);
                }
            }
            rest = later;
        }
        Ok(items)
    }

    /// Names who is told of committed items. The first one stays; it is held weakly.
    pub(crate) fn on_commit(&self, observer: Weak<dyn Committed>) {
        let _ = self.observer.set(observer);
    }

    /// The vendor store: the session runtime writes the journals this service reads.
    pub(crate) fn records(&self) -> &VendorStore {
        &self.store
    }

    /// The time of the host's clock.
    pub(crate) fn now(&self) -> jiff::Timestamp {
        jiff::Timestamp::try_from(self.clock.now()).unwrap_or_default()
    }

    /// `text` with the stored secrets masked. A read waits for [`Masker::ready`] first where the
    /// values of the present unlock must be in the mask.
    pub(crate) fn redact(&self, text: &str) -> String {
        self.mask.redact(text).into_owned()
    }

    /// The redactor every text of this host goes through.
    pub(crate) fn mask(&self) -> Arc<dyn Masker> {
        Arc::clone(&self.mask)
    }

    /// Ends the publishers and closes the vendor store. Call before the vault shuts down.
    pub(crate) async fn close(&self, deadline: Duration) -> Result<(), Error> {
        self.stop.cancel();
        let publishers = self.supervisor.shutdown(deadline).await;
        self.store.close(deadline).await?;
        publishers
    }

    fn sessions(&self) -> MutexGuard<'_, HashMap<String, Arc<live::SessionLive>>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs inside the vault's lock guard: memory only, no waiting.
    fn on_vault(&self, snapshot: &Snapshot) {
        let locked = snapshot.state != State::Unlocked;
        self.locked.store(locked, Ordering::Release);
        if !locked {
            return;
        }
        // Before the sessions are emptied, so that a publisher that lands later sees it.
        self.locks.fetch_add(1, Ordering::Release);
        // Decrypted views never outlive the unlock that read them.
        self.views.clear();
        self.originals.forget();
        for (session, live) in self.sessions().iter() {
            live.drop_content();
            self.hub.clear_ring(&topics::delta_topic(session));
        }
    }

    /// The unlocked epoch a read starts in; `None` while the vault is locked or unknown.
    fn epoch(&self) -> Option<Snapshot> {
        Some(self.vault.snapshot()).filter(|snapshot| snapshot.state == State::Unlocked)
    }

    /// [`Transcripts::epoch`] with the protected values of that unlock masked: what a read
    /// starts with.
    async fn read_epoch(&self) -> Result<Option<Snapshot>, Error> {
        let epoch = self.epoch();
        if epoch.is_some() {
            self.mask.ready().await?;
        }
        Ok(epoch)
    }

    /// Whether a text masked under `masked` in the unlock `epoch` may still be sent, asked when
    /// it is.
    fn sendable(&self, epoch: Snapshot, masked: u64) -> Arc<dyn Fn() -> bool + Send + Sync> {
        let (vault, mask) = (self.vault.clone(), Arc::clone(&self.mask));
        Arc::new(move || vault.snapshot() == epoch && mask.generation() == masked)
    }

    /// Whether nothing locked the vault since `epoch`.
    fn still(&self, epoch: &Snapshot) -> bool {
        self.vault.snapshot() == *epoch
    }
}

/// A stored subagent as a resume takes it, from its opened content.
fn subagent_item(session: &str, stored: &StoredItem, plain: &[u8]) -> Result<Item, Error> {
    let meta = &stored.metadata;
    let content = content::decode(Kind::Subagent, plain)?;
    let metadata = SubagentMetadata {
        status: meta.status.clone(),
        task_id: meta.task_id.clone(),
        tool_name: meta.tool.clone(),
        steps: meta.step_count,
        duration: meta.duration_millis.saturating_mul(1_000_000),
        background: meta.background,
        model_id: meta.model.clone(),
        report_sent: meta.report_sent.clone(),
    };
    Ok(Item {
        id: stored.id.clone(),
        session_id: session.to_owned(),
        turn_id: stored.turn_id.clone(),
        kind: Kind::Subagent,
        seq: u64::try_from(stored.sequence).unwrap_or_default(),
        revision: u64::try_from(stored.revision - 1).unwrap_or_default(),
        created_at: None,
        updated_at: None,
        raw_ref: String::new(),
        content_truncated: false,
        raw_truncated: false,
        content_original_size: 0,
        raw_original_size: 0,
        metadata: Some(Metadata::Subagent(metadata)),
        content,
    })
}

fn session_error(err: Error) -> Error {
    match refusal_of(&err) {
        Some(Refusal::SessionNotFound) => Error::new(Code::TranscriptSessionNotFound, "the transcript session does not exist"),
        _ => err,
    }
}

fn no_item() -> Error {
    Error::new(Code::TranscriptItemNotFound, "the transcript item does not exist in this session")
}

fn item_error(err: Error) -> Error {
    match refusal_of(&err) {
        Some(Refusal::ItemNotFound) => no_item(),
        _ => err,
    }
}

/// Whether a read failed only because the vault locked while it ran.
fn locked_meanwhile(err: &Error) -> bool {
    refusal_of(err) == Some(Refusal::VaultLocked)
}

fn not_negative(before: i64) -> Result<(), Error> {
    if before < 0 {
        Err(Error::new(Code::InvalidArgument, "transcript rows cursor and limit must not be negative"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/transcript.rs"]
pub(crate) mod tests;
