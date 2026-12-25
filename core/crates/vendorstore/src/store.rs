//! The open store and what its calls share.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::{rfc3339_utc, Clock};
use fugue_platform::errcode::Error;
use fugue_platform::ids::Random;
use fugue_storage::rusqlite::Connection;
use fugue_storage::Store;
use fugue_vault::sealing::KeyCache;
use fugue_vault::Vault;

use crate::changes::CHANGE_JOURNAL_RETENTION;
use crate::writer::Writer;

/// Bounds a test may shrink.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    /// The newest rows of the change journal that are kept. Zero means the default.
    pub change_retention: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self { change_retention: CHANGE_JOURNAL_RETENTION }
    }
}

/// What the work on the storage thread needs.
pub(crate) struct Context {
    pub(crate) vault: Vault,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) random: Arc<dyn Random>,
    /// Purge barriers: what keeps a session refused when the outcome of its purge is unknown.
    pub(crate) purges: KeyCache,
    pub(crate) change_retention: usize,
    #[cfg(test)]
    pub(crate) probe: crate::tests::Probe,
}

impl Context {
    /// The time to stamp, as the Go host writes it.
    pub(crate) fn now(&self) -> String {
        rfc3339_utc(self.clock.now())
    }
}

/// The vendor store of one host process.
pub struct VendorStore {
    pub(crate) store: Arc<Store>,
    pub(crate) context: Arc<Context>,
    pub(crate) writer: Writer,
}

impl VendorStore {
    /// Starts the writer, so it must be called inside a tokio runtime.
    pub fn new(store: Arc<Store>, vault: Vault, clock: Arc<dyn Clock>, random: Arc<dyn Random>, config: Config) -> Result<Self, Error> {
        let change_retention = match config.change_retention {
            0 => CHANGE_JOURNAL_RETENTION,
            kept => kept,
        };
        let context = Arc::new(Context {
            vault,
            clock,
            random,
            purges: KeyCache::new(),
            change_retention,
            #[cfg(test)]
            probe: Default::default(),
        });
        let writer = Writer::start(Arc::clone(&store), Arc::clone(&context))?;
        Ok(Self { store, context, writer })
    }

    /// Refuses new appends, commits the queued ones and waits up to `deadline` for that.
    pub async fn close(&self, deadline: Duration) -> Result<(), Error> {
        self.writer.close(deadline).await
    }

    /// Runs `work` on the storage thread with the context.
    pub(crate) async fn run<T, F>(&self, work: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection, &Context) -> Result<T, Error> + Send + 'static,
    {
        let context = Arc::clone(&self.context);
        self.store.call(move |conn| work(conn, &context)).await
    }
}
