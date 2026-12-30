//! Indexed reads for the transcript rows: where a turn starts, a bounded range, the parents of a
//! set of task ids and the subagent runs. Each statement names an index of migration 0041, so none
//! walks the session. A list of ids travels as one JSON array parameter.

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::{params, Connection, OptionalExtension as _};

use crate::error::{invalid, sql, unavailable};
use crate::read::{item_columns, items, page, turn_join, MAX_PAGE, NEWEST_BETWEEN, NEWEST_FROM};
use crate::store::VendorStore;
use crate::types::{StoredItem, SubagentRun};

/// The most items one range read returns.
const MAX_RANGE_ITEMS: usize = 5000;
/// The most items one subagent read returns.
const MAX_SUBAGENT_ITEMS: usize = 50_000;
/// The most ids one parent read takes.
const MAX_PARENT_IDS: usize = 6000;

/// The indexed expression of a nested item's task id, repeated verbatim so the index serves it.
macro_rules! task {
    () => {
        "json_extract(i.metadata,'$.task_id')"
    };
}
/// The id list is the outer loop (CROSS JOIN fixes the order): one index seek per id.
macro_rules! listed {
    () => {
        concat!("SELECT ", item_columns!(), " FROM json_each(?1) j CROSS JOIN vendor_transcript_items i", turn_join!())
    };
}
macro_rules! newest_of {
    ($filter:expr) => {
        concat!(
            "SELECT ",
            item_columns!(),
            " FROM (SELECT * FROM vendor_transcript_items i WHERE i.session_id=?1 AND ",
            $filter,
            " ORDER BY i.sequence DESC LIMIT ?2) AS i",
            turn_join!()
        )
    };
}

pub(crate) const PARENT_CANDIDATES: &str = concat!(
    listed!(),
    "WHERE i.session_id=?2 AND i.item_id=j.value UNION ",
    listed!(),
    "WHERE i.session_id=?2 AND i.kind='subagent' AND ",
    task!(),
    "=j.value"
);
pub(crate) const NESTED_UNDER: &str = concat!(
    listed!(),
    "WHERE i.session_id=?2 AND ",
    task!(),
    "=j.value AND i.item_id<>?3 AND (?4<=0 OR i.sequence<?4) ORDER BY i.sequence DESC LIMIT ?5"
);
pub(crate) const SUBAGENT_ITEMS: &str = newest_of!("i.kind='subagent'");
pub(crate) const NESTED_ITEMS: &str = newest_of!(concat!(task!(), " IS NOT NULL"));
/// Each arm names its index: without that the planner takes the (session, kind) one and reads
/// every tool call of the session.
pub(crate) const UNSETTLED: &str = concat!(
    "SELECT ",
    item_columns!(),
    " FROM vendor_transcript_items i INDEXED BY idx_vendor_items_subagents",
    turn_join!(),
    "WHERE i.session_id=?1 AND i.kind='subagent' AND json_extract(i.metadata,'$.status') IN ('pending','running')",
    " UNION ALL SELECT ",
    item_columns!(),
    " FROM vendor_transcript_items i INDEXED BY idx_vendor_items_nested",
    turn_join!(),
    "WHERE i.session_id=?1 AND ",
    task!(),
    " IS NOT NULL AND i.kind='tool_call' AND json_extract(i.metadata,'$.status') IN ('pending','running')"
);

/// The tool calls of the session itself stored as not ended, after a sequence; those under a task
/// id are in [`UNSETTLED`]. No index holds the status, so this walks the tool calls after the
/// sequence in their own index: it is for the end of a process and a resume, not for a read of the
/// rows.
pub(crate) const UNSETTLED_CALLS: &str = concat!(
    "SELECT ",
    item_columns!(),
    " FROM vendor_transcript_items i INDEXED BY idx_vendor_items_tool_calls",
    turn_join!(),
    "WHERE i.session_id=?1 AND i.sequence>?2 AND i.kind='tool_call' AND ",
    task!(),
    " IS NULL AND json_extract(i.metadata,'$.status') IN ('pending','running') ORDER BY i.sequence"
);

/// The messages steered into a turn after a sequence that the vendor has not taken. It walks the
/// items after the sequence: it is for the end of a process and a resume, not for a read of the rows.
pub(crate) const WAITING_MESSAGES: &str = concat!(
    "SELECT ",
    item_columns!(),
    " FROM vendor_transcript_items i INDEXED BY vendor_transcript_session_sequence",
    turn_join!(),
    "WHERE i.session_id=?1 AND i.sequence>?2 AND i.kind='user_message' AND json_extract(i.metadata,'$.status')='awaiting_vendor'",
    " ORDER BY i.sequence"
);
/// The messages of the person, the lead and Fugue, newest first: where the originals of the images
/// of a session are named.
const USER_MESSAGES: &str = concat!(
    "SELECT ",
    item_columns!(),
    " FROM vendor_transcript_items i",
    turn_join!(),
    "WHERE i.session_id=?1 AND i.kind='user_message' ORDER BY i.sequence DESC LIMIT ?2"
);
/// The newest reply, reasoning or tool call of the conversation itself, or the newest end of one (a finished compaction
/// or a reset): true when it is not an end. A subagent's work and the CLI's own answers (a model named in angle
/// brackets) are nothing a compaction shortens.
pub(crate) const COMPACTABLE: &str =
    "SELECT i.kind<>'notice' FROM vendor_transcript_items i INDEXED BY vendor_transcript_session_sequence \
     WHERE i.session_id=? AND ((i.kind IN ('assistant_message','reasoning','tool_call') \
     AND COALESCE(json_extract(i.metadata,'$.task_id'),'')='' AND COALESCE(json_extract(i.metadata,'$.model'),'') NOT LIKE '<%') \
     OR (i.kind='notice' AND json_extract(i.metadata,'$.code') IN ('compacted','conversation_reset'))) \
     ORDER BY i.sequence DESC LIMIT 1";

pub(crate) fn compactable(conn: &Connection, session: &str) -> Result<bool, Error> {
    let newest = conn.query_row(COMPACTABLE, [session], |row| row.get::<_, bool>(0)).optional();
    Ok(newest.map_err(sql("read what a compaction would shorten"))?.unwrap_or(false))
}

/// Orders items by sequence and drops repeats of one.
fn sorted_unique(mut found: Vec<StoredItem>) -> Vec<StoredItem> {
    found.sort_by_key(|item| item.sequence);
    found.dedup_by(|a, b| a.id == b.id);
    found
}

fn json_list(ids: &[String]) -> Result<String, Error> {
    serde_json::to_string(ids).map_err(unavailable)
}

fn parents(conn: &Connection, session: &str, ids: &[String]) -> Result<Vec<StoredItem>, Error> {
    Ok(sorted_unique(items(conn, PARENT_CANDIDATES, params![json_list(ids)?, session])?))
}

pub(crate) fn start_of_turn(conn: &Connection, session: &str, turn: &str) -> Result<Option<i64>, Error> {
    conn.query_row("SELECT MIN(sequence) FROM vendor_transcript_items WHERE session_id=? AND turn_id=?", [session, turn], |row| row.get(0))
        .map_err(sql("read the turn start"))
}

pub(crate) fn range(conn: &Connection, session: &str, from: i64, before: i64, limit: usize) -> Result<Vec<StoredItem>, Error> {
    if from < 0 || before < 0 {
        return Err(invalid("invalid page limit"));
    }
    let limit = page(limit, MAX_RANGE_ITEMS)? as i64;
    match before {
        0 => items(conn, NEWEST_FROM, params![session, limit, from]),
        _ => items(conn, NEWEST_BETWEEN, params![session, limit, from, before]),
    }
}

pub(crate) fn candidates(conn: &Connection, session: &str, ids: &[String]) -> Result<Vec<StoredItem>, Error> {
    if ids.len() > MAX_PARENT_IDS {
        return Err(invalid("too many ids"));
    }
    parents(conn, session, ids)
}

fn subagent_run(conn: &Connection, session: &str, run: &str, before: i64, limit: usize) -> Result<Option<SubagentRun>, Error> {
    let head = parents(conn, session, &[run.to_owned()])?;
    let Some(head) = head.into_iter().find(|item| item.id == run && item.kind == "subagent") else {
        return Ok(None);
    };
    let mut keys = vec![run.to_owned()];
    let task = &head.metadata.task_id;
    if !task.is_empty() && task != run {
        keys.push(task.clone());
    }
    // One more than the limit tells whether anything older was left out.
    let values = params![json_list(&keys)?, session, run, before, limit as i64 + 1];
    let mut found = sorted_unique(items(conn, NESTED_UNDER, values)?);
    let truncated = found.len() > limit;
    found.drain(..found.len().saturating_sub(limit));
    found.push(head);
    Ok(Some(SubagentRun { items: sorted_unique(found), truncated }))
}

impl VendorStore {
    /// The newest `limit` of the subagent items and the items nested under a task id.
    pub async fn subagent_related(&self, session_id: &str, limit: usize) -> Result<Vec<StoredItem>, Error> {
        let (session, limit) = (session_id.to_owned(), page(limit, MAX_SUBAGENT_ITEMS)?);
        self.run(move |conn, _| {
            let mut all = items(conn, SUBAGENT_ITEMS, params![session, limit as i64])?;
            all.extend(items(conn, NESTED_ITEMS, params![session, limit as i64])?);
            let mut all = sorted_unique(all);
            all.drain(..all.len().saturating_sub(limit));
            Ok(all)
        })
        .await
    }

    /// One subagent run: its item, on every page, and the newest `limit` of its direct children
    /// below `before` (zero: the newest page). `None` when the session has no such run.
    pub async fn subagent_run(&self, session_id: &str, run_id: &str, before: i64, limit: usize) -> Result<Option<SubagentRun>, Error> {
        let limit = page(limit, MAX_SUBAGENT_ITEMS)?;
        let (session, run) = (session_id.to_owned(), run_id.to_owned());
        self.run(move |conn, _| subagent_run(conn, &session, &run, before, limit)).await
    }

    /// The newest `limit` user messages, newest first.
    pub async fn user_messages(&self, session_id: &str, limit: usize) -> Result<Vec<StoredItem>, Error> {
        let (session, limit) = (session_id.to_owned(), page(limit, MAX_PAGE)? as i64);
        self.run(move |conn, _| items(conn, USER_MESSAGES, params![session, limit])).await
    }

    /// The newest `limit` subagent items, oldest first, for a resume that must reopen them.
    pub async fn subagent_items(&self, session_id: &str, limit: usize) -> Result<Vec<StoredItem>, Error> {
        let (session, limit) = (session_id.to_owned(), page(limit, MAX_PAGE)? as i64);
        // The kind is a literal, so the partial index applies.
        let statement = concat!(
            "SELECT ",
            item_columns!(),
            " FROM (SELECT * FROM vendor_transcript_items WHERE session_id=? AND kind='subagent'",
            " ORDER BY sequence DESC LIMIT ?) AS i",
            turn_join!(),
            "ORDER BY i.sequence"
        );
        self.run(move |conn, _| items(conn, statement, params![session, limit])).await
    }

    /// The subagent items and nested tool calls stored as not ended. Uncapped: a run left out
    /// would read as running for good, and only what never ended is returned.
    pub async fn unsettled_items(&self, session_id: &str) -> Result<Vec<StoredItem>, Error> {
        let session = session_id.to_owned();
        self.run(move |conn, _| items(conn, UNSETTLED, [session])).await
    }

    /// The session's own tool calls stored as not ended that were recorded after sequence `after`
    /// (zero: all of them), oldest first. Uncapped, as [`VendorStore::unsettled_items`].
    pub async fn unsettled_calls(&self, session_id: &str, after: i64) -> Result<Vec<StoredItem>, Error> {
        let session = session_id.to_owned();
        self.run(move |conn, _| items(conn, UNSETTLED_CALLS, params![session, after])).await
    }

    /// The session's messages recorded after sequence `after` (zero: all of them) that still wait
    /// for the vendor, oldest first. Uncapped, as [`VendorStore::unsettled_items`].
    pub async fn waiting_messages(&self, session_id: &str, after: i64) -> Result<Vec<StoredItem>, Error> {
        let session = session_id.to_owned();
        self.run(move |conn, _| items(conn, WAITING_MESSAGES, params![session, after])).await
    }
}
