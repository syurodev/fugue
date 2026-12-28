//! The journal, payload and transcript item reads.

use fugue_platform::errcode::Error;
use fugue_platform::redact::Secret;
use fugue_storage::rusqlite::{params, Connection, Params, Row};
use serde::de::DeserializeOwned;

use crate::error::{invalid, sql, unavailable, Refusal};
use crate::payload;
use crate::store::{Context, VendorStore};
use crate::types::{RecordedEvent, Session, StoredItem};

/// The largest page of events or items.
pub(crate) const MAX_PAGE: usize = 1000;

/// The item columns, over `vendor_transcript_items i LEFT JOIN vendor_turns t`.
macro_rules! item_columns {
    () => {
        "i.item_id,i.turn_id,i.kind,i.sequence,i.revision,COALESCE(i.payload_id,''),
         COALESCE(i.raw_payload_id,''),i.created_at,i.updated_at,i.metadata,COALESCE(t.origin,'')"
    };
}
/// The turn that gives an item its origin.
macro_rules! turn_join {
    () => {
        " LEFT JOIN vendor_turns t ON t.session_id=i.session_id AND t.turn_id=i.turn_id "
    };
}
pub(crate) use {item_columns, turn_join};

macro_rules! newest {
    ($bounds:literal) => {
        concat!(
            "SELECT ",
            item_columns!(),
            " FROM (SELECT * FROM vendor_transcript_items WHERE session_id=?1 ",
            $bounds,
            " ORDER BY sequence DESC LIMIT ?2) AS i",
            turn_join!(),
            "ORDER BY i.sequence"
        )
    };
}
/// The newest items of a range, oldest first. Each is a plain reverse range scan of the sequence
/// index.
pub(crate) const NEWEST: &str = newest!("");
pub(crate) const NEWEST_BEFORE: &str = newest!("AND sequence<?3");
pub(crate) const NEWEST_FROM: &str = newest!("AND sequence>=?3");
pub(crate) const NEWEST_BETWEEN: &str = newest!("AND sequence>=?3 AND sequence<?4");

/// The parser's own error quotes the stored value, so it is dropped.
fn decoded<T: DeserializeOwned>(metadata: &str) -> Result<T, Error> {
    serde_json::from_str(metadata).map_err(|_| unavailable("stored metadata is not valid"))
}

fn scan_item(row: &Row<'_>) -> Result<(String, StoredItem), fugue_storage::rusqlite::Error> {
    let item = StoredItem {
        id: row.get(0)?,
        turn_id: row.get(1)?,
        kind: row.get(2)?,
        sequence: row.get(3)?,
        revision: row.get(4)?,
        payload_id: row.get(5)?,
        raw_payload_id: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
        turn_origin: row.get(10)?,
        metadata: Default::default(),
    };
    Ok((row.get(9)?, item))
}

/// Runs an item statement and decodes its rows.
pub(crate) fn items(conn: &Connection, statement: &str, values: impl Params) -> Result<Vec<StoredItem>, Error> {
    let failed = sql("read the transcript");
    let mut statement = conn.prepare(statement).map_err(&failed)?;
    let rows = statement.query_map(values, scan_item).map_err(&failed)?;
    rows.map(|row| {
        let (metadata, mut item) = row.map_err(&failed)?;
        item.metadata = decoded(&metadata)?;
        Ok(item)
    })
    .collect()
}

pub(crate) fn item(conn: &Connection, session: &str, id: &str) -> Result<StoredItem, Error> {
    let statement =
        concat!("SELECT ", item_columns!(), " FROM vendor_transcript_items i", turn_join!(), "WHERE i.session_id=? AND i.item_id=?");
    items(conn, statement, [session, id])?.pop().ok_or_else(|| Refusal::ItemNotFound.error())
}

pub(crate) fn newest(conn: &Connection, session: &str, before: i64, limit: usize) -> Result<Vec<StoredItem>, Error> {
    let limit = page(limit, MAX_PAGE)? as i64;
    match before {
        0 => items(conn, NEWEST, params![session, limit]),
        _ => items(conn, NEWEST_BEFORE, params![session, limit, before]),
    }
}

pub(crate) fn after(conn: &Connection, session: &str, after: i64, limit: usize) -> Result<Vec<StoredItem>, Error> {
    if after < 0 {
        return Err(invalid("invalid page limit"));
    }
    let limit = page(limit, MAX_PAGE)? as i64;
    let statement = concat!(
        "SELECT ",
        item_columns!(),
        " FROM vendor_transcript_items i",
        turn_join!(),
        "WHERE i.session_id=? AND i.sequence>? ORDER BY i.sequence LIMIT ?"
    );
    items(conn, statement, params![session, after, limit])
}

fn content(conn: &Connection, context: &Context, session: &str, item: &StoredItem) -> Result<Option<Secret<Vec<u8>>>, Error> {
    if item.payload_id.is_empty() {
        return Ok(None);
    }
    payload::read(conn, context, session, &item.payload_id).map(Some)
}

fn unlocked(context: &Context) -> bool {
    context.vault.snapshot().state == fugue_vault::State::Unlocked
}

fn events_since(conn: &Connection, session: &str, after: i64, limit: usize) -> Result<Vec<RecordedEvent>, Error> {
    let failed = sql("read the events");
    let mut statement = conn
        .prepare(
            "SELECT sequence,event_type,COALESCE(payload_id,''),recorded_at,metadata,
                 COALESCE((SELECT origin FROM vendor_turns WHERE session_id=vendor_events.session_id
                     AND turn_id=COALESCE(json_extract(vendor_events.metadata,'$.ItemTurnID'),json_extract(vendor_events.metadata,'$.TurnID'))),
                     json_extract(vendor_events.metadata,'$.TurnOrigin'),'')
             FROM vendor_events WHERE session_id=? AND sequence>? ORDER BY sequence LIMIT ?",
        )
        .map_err(&failed)?;
    let rows = statement
        .query_map(params![session, after, limit as i64], |row| {
            let event = RecordedEvent {
                sequence: row.get(0)?,
                kind: row.get(1)?,
                payload_id: row.get(2)?,
                recorded_at: row.get(3)?,
                turn_origin: row.get(5)?,
                metadata: Default::default(),
            };
            Ok((row.get::<_, String>(4)?, event))
        })
        .map_err(&failed)?;
    rows.map(|row| {
        let (metadata, mut event) = row.map_err(&failed)?;
        event.metadata = decoded(&metadata)?;
        Ok(event)
    })
    .collect()
}

pub(crate) fn page(limit: usize, most: usize) -> Result<usize, Error> {
    if (1..=most).contains(&limit) {
        Ok(limit)
    } else {
        Err(invalid("invalid page limit"))
    }
}

impl VendorStore {
    /// Events after `after`, oldest first.
    pub async fn events_since(&self, session_id: &str, after: i64, limit: usize) -> Result<Vec<RecordedEvent>, Error> {
        let (session, limit) = (session_id.to_owned(), page(limit, MAX_PAGE)?);
        self.run(move |conn, _| events_since(conn, &session, after, limit)).await
    }

    /// The plaintext of a payload, only while the vault stays unlocked.
    pub async fn open_payload(&self, session_id: &str, payload_id: &str) -> Result<Secret<Vec<u8>>, Error> {
        let (session, id) = (session_id.to_owned(), payload_id.to_owned());
        self.run(move |conn, context| payload::read(conn, context, &session, &id)).await
    }

    /// The session's title; `None` when it has none, or while it cannot be opened, as when the
    /// vault is locked.
    pub async fn session_title(&self, info: &Session) -> Option<Secret<String>> {
        if info.title_payload_id.is_empty() {
            return None;
        }
        let plain = self.open_payload(&info.id, &info.title_payload_id).await.ok()?;
        std::str::from_utf8(plain.reveal()).ok().map(|title| Secret::new(title.to_owned()))
    }

    /// The newest `limit` items before the sequence `before` (zero: the tail), oldest first.
    pub async fn transcript(&self, session_id: &str, before: i64, limit: usize) -> Result<Vec<StoredItem>, Error> {
        let session = session_id.to_owned();
        self.run(move |conn, _| newest(conn, &session, before, limit)).await
    }

    /// The oldest `limit` items after the sequence `after`.
    pub async fn transcript_after(&self, session_id: &str, after: i64, limit: usize) -> Result<Vec<StoredItem>, Error> {
        let session = session_id.to_owned();
        self.run(move |conn, _| self::after(conn, &session, after, limit)).await
    }

    /// One item's projection without its content, which a locked vault still shows.
    pub async fn stored_item(&self, session_id: &str, item_id: &str) -> Result<StoredItem, Error> {
        let (session, id) = (session_id.to_owned(), item_id.to_owned());
        self.run(move |conn, _| item(conn, &session, &id)).await
    }

    /// One item and its content, while the vault is unlocked.
    pub async fn read_item(&self, session_id: &str, item_id: &str) -> Result<(StoredItem, Option<Secret<Vec<u8>>>), Error> {
        let (session, id) = (session_id.to_owned(), item_id.to_owned());
        self.run(move |conn, context| {
            if !unlocked(context) {
                return Err(Refusal::VaultLocked.error());
            }
            let item = item(conn, &session, &id)?;
            let content = content(conn, context, &session, &item)?;
            Ok((item, content))
        })
        .await
    }

    /// The newest plan item and its content; `None` when there is none or the vault is locked.
    pub async fn latest_plan_item(&self, session_id: &str) -> Result<Option<(StoredItem, Option<Secret<Vec<u8>>>)>, Error> {
        let session = session_id.to_owned();
        let statement = concat!(
            "SELECT ",
            item_columns!(),
            " FROM vendor_transcript_items i",
            turn_join!(),
            "WHERE i.session_id=? AND i.kind='plan' ORDER BY i.sequence DESC LIMIT 1"
        );
        self.run(move |conn, context| {
            if !unlocked(context) {
                return Ok(None);
            }
            let Some(item) = items(conn, statement, [&session])?.pop() else { return Ok(None) };
            let content = content(conn, context, &session, &item)?;
            Ok(Some((item, content)))
        })
        .await
    }
}
