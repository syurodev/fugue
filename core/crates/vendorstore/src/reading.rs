//! Reads that share one store call. Every call queues behind the writes of the running sessions, so
//! what a screen needs is read in as few calls as its size allows: on a slow disk each call is a
//! wait of its own.

use fugue_platform::errcode::Error;
use fugue_platform::redact::Secret;
use fugue_storage::rusqlite::Connection;

use crate::error::Refusal;
use crate::store::{Context, VendorStore};
use crate::types::{Session, StoredItem};
use crate::{overview, payload, read, rows, session};

/// One call stops opening payloads once it holds this much plaintext, so that it holds neither the
/// storage thread nor memory for long. The payload that reaches it is still returned whole.
pub(crate) const OPEN_BYTES: usize = 4 << 20;
/// The most payloads one call opens, however small they are.
pub(crate) const OPEN_COUNT: usize = 1024;

/// What one call of [`VendorStore::reading`] may read. Nothing is written between its reads.
pub struct Reading<'a> {
    conn: &'a Connection,
    context: &'a Context,
}

impl Reading<'_> {
    /// As [`VendorStore::snapshot`].
    pub fn snapshot(&self, session_id: &str) -> Result<Session, Error> {
        session::read(self.conn, session_id)
    }

    /// As [`VendorStore::transcript`].
    pub fn transcript(&self, session_id: &str, before: i64, limit: usize) -> Result<Vec<StoredItem>, Error> {
        read::newest(self.conn, session_id, before, limit)
    }

    /// The oldest `limit` items after the sequence `after`.
    pub fn transcript_after(&self, session_id: &str, after: i64, limit: usize) -> Result<Vec<StoredItem>, Error> {
        read::after(self.conn, session_id, after, limit)
    }

    /// The newest `limit` items from `from` and below `before` (zero: no upper bound), oldest first.
    pub fn transcript_range(&self, session_id: &str, from: i64, before: i64, limit: usize) -> Result<Vec<StoredItem>, Error> {
        rows::range(self.conn, session_id, from, before, limit)
    }

    /// The lowest sequence of the turn's items; `None` when it has none.
    pub fn turn_start(&self, session_id: &str, turn_id: &str) -> Result<Option<i64>, Error> {
        rows::start_of_turn(self.conn, session_id, turn_id)
    }

    /// As [`VendorStore::stored_item`], with `None` for an item that is not stored.
    pub fn stored_item(&self, session_id: &str, item_id: &str) -> Result<Option<StoredItem>, Error> {
        match read::item(self.conn, session_id, item_id) {
            Ok(item) => Ok(Some(item)),
            Err(err) if crate::refusal_of(&err) == Some(Refusal::ItemNotFound) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// The items with one of these ids and the subagent items with one of them as task id: the
    /// possible parents of nested items. Metadata only, oldest first.
    pub fn parent_candidates(&self, session_id: &str, ids: &[String]) -> Result<Vec<StoredItem>, Error> {
        rows::candidates(self.conn, session_id, ids)
    }

    /// Whether the conversation holds anything a compaction would shorten: a reply, reasoning or a tool call newer than
    /// its last finished compaction or reset.
    pub fn compactable(&self, session_id: &str) -> Result<bool, Error> {
        rows::compactable(self.conn, session_id)
    }

    /// As [`VendorStore::session_title`].
    pub fn session_title(&self, info: &Session) -> Option<Secret<String>> {
        if info.title_payload_id.is_empty() {
            return None;
        }
        let plain = payload::read(self.conn, self.context, &info.id, &info.title_payload_id).ok()?;
        std::str::from_utf8(plain.reveal()).ok().map(|title| Secret::new(title.to_owned()))
    }

    /// As [`VendorStore::last_turn_outcome`].
    pub fn last_turn_outcome(&self, session_id: &str) -> Result<String, Error> {
        overview::last_outcome(self.conn, session_id)
    }
}

/// Opens the payloads in order until the bounds of one call or the first that cannot be opened,
/// which ends the list.
fn open_some(conn: &Connection, context: &Context, session_id: &str, ids: &[String]) -> Vec<Result<Secret<Vec<u8>>, Error>> {
    let (mut opened, mut bytes) = (Vec::new(), 0);
    for id in ids.iter().take(OPEN_COUNT) {
        // Under the same rules as a payload read alone: its own vault epoch and the purge barrier.
        let plain = payload::read(conn, context, session_id, id);
        let size = plain.as_ref().ok().map(|data| data.reveal().len());
        opened.push(plain);
        let Some(size) = size else { break };
        bytes += size;
        if bytes >= OPEN_BYTES {
            break;
        }
    }
    opened
}

impl VendorStore {
    /// Runs `work`, which only reads, in one store call.
    pub async fn reading<T, F>(&self, work: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce(&Reading<'_>) -> Result<T, Error> + Send + 'static,
    {
        self.run(move |conn, context| work(&Reading { conn, context })).await
    }

    /// The first of `payload_ids` as [`VendorStore::open_payload`] opens them, in one store call:
    /// at least one of a list that is not empty, and no more than the bounds of a call. The caller
    /// asks again for the rest. A payload that cannot be opened ends the list with its error.
    pub async fn open_payloads(&self, session_id: &str, payload_ids: Vec<String>) -> Result<Vec<Result<Secret<Vec<u8>>, Error>>, Error> {
        let session = session_id.to_owned();
        self.run(move |conn, context| Ok(open_some(conn, context, &session, &payload_ids))).await
    }
}
