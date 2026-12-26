//! The reading of one item: its row, roots and links, and, while the vault is unlocked, what is
//! sealed.

use fugue_storage::db_error;
use fugue_storage::rusqlite::types::Type;
use fugue_storage::rusqlite::{self, Connection, OptionalExtension, Row, Transaction};

use crate::error::{not_found, Failure};
use crate::journal;
use crate::records::{Link, Note, Snapshot, Step, WorkItem, WorkItemSummary};
use crate::seal::{self, Access};
use crate::store::{commit, Parts, WorkItems};
use crate::time::from_millis;

pub(crate) const ITEM_COLUMNS: &str = "item_id, kind, external_key, external_site, board_key, workspace_id, \
     status_category, archived_at, revision, created_at, updated_at, sealed";

/// A stored word this build does not know fails the read.
pub(crate) fn word<T>(row: &Row<'_>, at: usize, parse: fn(&str) -> Option<T>) -> rusqlite::Result<T> {
    let text: String = row.get(at)?;
    parse(&text).ok_or_else(|| rusqlite::Error::FromSqlConversionFailure(at, Type::Text, "unknown stored word".into()))
}

pub(crate) fn unsigned(row: &Row<'_>, at: usize) -> rusqlite::Result<u64> {
    let value: i64 = row.get(at)?;
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(at, value))
}

/// The unsealed part of a `work_items` row and its sealed title.
pub(crate) fn summary_row(row: &Row<'_>, vault_locked: bool) -> rusqlite::Result<(WorkItemSummary, Vec<u8>)> {
    let summary = WorkItemSummary {
        item_id: row.get(0)?,
        kind: word(row, 1, crate::types::Kind::parse)?,
        external_key: row.get(2)?,
        external_site: row.get(3)?,
        board_key: row.get(4)?,
        workspace_id: row.get(5)?,
        status_category: word(row, 6, crate::types::StatusCategory::parse)?,
        archived_at: row.get::<_, Option<i64>>(7)?.map(from_millis),
        revision: unsigned(row, 8)?,
        created_at: from_millis(row.get(9)?),
        updated_at: from_millis(row.get(10)?),
        vault_locked,
        title: String::new(),
        snapshot: None,
    };
    Ok((summary, row.get(11)?))
}

/// One item as it is now.
pub(crate) fn load_item(conn: &Connection, access: &Access<'_>, item_id: &str) -> Result<WorkItem, Failure> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM work_items WHERE item_id = ?1");
    let row = conn.query_row(&sql, [item_id], |row| summary_row(row, !access.unlocked())).optional()?;
    let Some((row, sealed_title)) = row else { return Err(not_found("work item not found")) };
    let mut item = WorkItem {
        item_id: row.item_id,
        kind: row.kind,
        external_key: row.external_key,
        external_site: row.external_site,
        board_key: row.board_key,
        workspace_id: row.workspace_id,
        status_category: row.status_category,
        archived_at: row.archived_at,
        revision: row.revision,
        created_at: row.created_at,
        updated_at: row.updated_at,
        vault_locked: row.vault_locked,
        title: String::new(),
        roots: roots(conn, item_id)?,
        snapshot: None,
        links: links(conn, item_id)?,
        steps: Vec::new(),
        note: None,
    };
    if !access.unlocked() {
        return Ok(item);
    }
    if item.kind == crate::types::Kind::Local {
        item.title = access.open(seal::item(item_id), &sealed_title)?;
    }
    item.snapshot = load_snapshot(conn, access, item_id)?;
    item.steps = steps(conn, access, item_id)?;
    item.note = load_note(conn, access, item_id)?;
    Ok(item)
}

fn roots(conn: &Connection, item_id: &str) -> Result<Vec<String>, Failure> {
    let mut statement = conn.prepare("SELECT root_name FROM work_item_roots WHERE item_id = ?1 ORDER BY root_name")?;
    let rows = statement.query_map([item_id], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) const LINK_COLUMNS: &str = "link_id, item_id, target_kind, target_ref, source, state, first_at, last_at";

pub(crate) fn link_row(row: &Row<'_>) -> rusqlite::Result<Link> {
    Ok(Link {
        link_id: row.get(0)?,
        item_id: row.get(1)?,
        target_kind: word(row, 2, crate::types::LinkTargetKind::parse)?,
        target_ref: row.get(3)?,
        source: word(row, 4, crate::types::LinkSource::parse)?,
        state: word(row, 5, crate::types::LinkState::parse)?,
        first_at: from_millis(row.get(6)?),
        last_at: from_millis(row.get(7)?),
    })
}

fn links(conn: &Connection, item_id: &str) -> Result<Vec<Link>, Failure> {
    let sql = format!("SELECT {LINK_COLUMNS} FROM work_item_links WHERE item_id = ?1 ORDER BY first_at ASC, link_id ASC");
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map([item_id], link_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn load_snapshot(conn: &Connection, access: &Access<'_>, item_id: &str) -> Result<Option<Snapshot>, Failure> {
    let row = conn
        .query_row(
            "SELECT source, status_name, status_category, fetched_at, sealed FROM work_item_snapshots WHERE item_id = ?1",
            [item_id],
            |row| {
                let source = word(row, 0, crate::types::SnapshotSource::parse)?;
                let category = word(row, 2, crate::types::StatusCategory::parse)?;
                Ok((source, row.get::<_, String>(1)?, category, row.get::<_, i64>(3)?, row.get::<_, Vec<u8>>(4)?))
            },
        )
        .optional()?;
    let Some((source, status_name, status_category, fetched_at, sealed)) = row else { return Ok(None) };
    let payload = access.open_snapshot(item_id, &sealed)?;
    Ok(Some(Snapshot {
        source,
        status_name,
        status_category,
        fetched_at: from_millis(fetched_at),
        title: payload.title.unwrap_or_default(),
        assignee: payload.assignee.unwrap_or_default(),
        fields: payload.fields.unwrap_or_default(),
    }))
}

fn steps(conn: &Connection, access: &Access<'_>, item_id: &str) -> Result<Vec<Step>, Failure> {
    let mut statement =
        conn.prepare("SELECT step_id, position, done, sealed FROM work_item_steps WHERE item_id = ?1 ORDER BY position ASC")?;
    let rows = statement.query_map([item_id], |row| {
        let position: u32 = row.get(1)?;
        let done: i64 = row.get(2)?;
        let step = Step { step_id: row.get(0)?, position, done: done != 0, content: String::new() };
        Ok((step, row.get::<_, Vec<u8>>(3)?))
    })?;
    rows.map(|row| {
        let (mut step, sealed) = row?;
        step.content = access.open(seal::step(&step.step_id), &sealed)?;
        Ok(step)
    })
    .collect()
}

fn load_note(conn: &Connection, access: &Access<'_>, item_id: &str) -> Result<Option<Note>, Failure> {
    let row = conn
        .query_row("SELECT revision, sealed FROM work_item_notes WHERE item_id = ?1", [item_id], |row| {
            Ok((unsigned(row, 0)?, row.get::<_, Vec<u8>>(1)?))
        })
        .optional()?;
    let Some((revision, sealed)) = row else { return Ok(None) };
    Ok(Some(Note { revision, markdown: access.open(seal::note(item_id), &sealed)? }))
}

/// The workspace and revision of an item that exists.
pub(crate) fn item_head(conn: &Connection, item_id: &str) -> Result<(String, u64), Failure> {
    let head = conn
        .query_row("SELECT workspace_id, revision FROM work_items WHERE item_id = ?1", [item_id], |row| {
            Ok((row.get(0)?, unsigned(row, 1)?))
        })
        .optional()?;
    head.ok_or_else(|| not_found("work item not found"))
}

/// Ends a change of an item: reads it back, records `kind` and commits.
pub(crate) fn finish_item(
    parts: &Parts,
    access: &Access<'_>,
    tx: Transaction<'_>,
    item_id: &str,
    kind: &'static str,
) -> Result<WorkItem, Failure> {
    let item = load_item(&tx, access, item_id)?;
    let change = journal::append(&tx, item_id, &item.workspace_id, kind, parts.clock.now())?;
    access.held(|| commit(tx))?;
    parts.events.changed(&change);
    Ok(item)
}

impl WorkItems {
    /// One item. While the vault is locked the sealed fields are left out.
    pub async fn get_work_item(&self, item_id: &str) -> Result<WorkItem, Failure> {
        let item_id = item_id.to_owned();
        self.db(move |parts, conn| {
            let access = Access::new(&parts.vault);
            let tx = conn.transaction().map_err(|err| db_error("begin get work item", err))?;
            let item = load_item(&tx, &access, &item_id)?;
            access.held(|| Ok(item))
        })
        .await
    }
}
