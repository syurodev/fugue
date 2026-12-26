//! The metadata-only journal of changes behind the `workitems` topic, and the topic's snapshot.

use std::time::SystemTime;

use fugue_storage::db_error;
use fugue_storage::rusqlite::{self, params, Transaction};

use crate::error::Failure;
use crate::list::hydrate;
use crate::read::{item_head, summary_row, ITEM_COLUMNS};
use crate::records::WorkItemSummary;
use crate::seal::Access;
use crate::store::{commit, WorkItems};
use crate::time::{from_millis, millis};

/// The rows the journal keeps.
pub const JOURNAL_RETENTION: u32 = 4096;
/// The most items of a topic snapshot.
pub const SNAPSHOT_MAX_ITEMS: u32 = 200;

/// The words of the changes.
pub mod change_kind {
    /// A local or Jira item was made.
    pub const CREATED: &str = "work_item_created";
    /// A Jira snapshot was stored.
    pub const SNAPSHOT_UPDATED: &str = "work_item_snapshot_updated";
    /// A link was made or changed.
    pub const LINKED: &str = "work_item_linked";
    /// A link was dismissed.
    pub const LINK_DISMISSED: &str = "work_item_link_dismissed";
    /// The roots were replaced.
    pub const ROOTS_UPDATED: &str = "work_item_roots_updated";
    /// The checklist was replaced.
    pub const STEPS_UPDATED: &str = "work_item_steps_updated";
    /// The note was written.
    pub const NOTE_UPDATED: &str = "work_item_note_updated";
    /// The status of a local item changed.
    pub const STATUS_UPDATED: &str = "work_item_status_updated";
    /// An item was archived.
    pub const ARCHIVED: &str = "work_item_archived";
    /// An item was brought back.
    pub const RESTORED: &str = "work_item_restored";
    /// The pull requests of an item were read again.
    pub const PR_UPDATED: &str = "work_item_pr_updated";
}

/// One change. It carries no content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The place in the journal.
    pub sequence: u64,
    /// The item that changed.
    pub item_id: String,
    /// The workspace of the item.
    pub workspace_id: String,
    /// One of [`change_kind`].
    pub kind: String,
    /// When.
    pub at: SystemTime,
}

/// The items changed last and the journal position of one read.
#[derive(Debug, Clone)]
pub struct TopicSnapshot {
    /// At most 200 items, archived ones too.
    pub items: Vec<WorkItemSummary>,
    /// The position of the last change; 0 with none.
    pub sequence: u64,
    /// The vault was locked: the items carry metadata only.
    pub vault_locked: bool,
}

/// Why the journal could not be read from a position.
#[derive(Debug)]
pub enum ChangesError {
    /// The rows after the position were pruned: take a snapshot again.
    TooOld,
    /// The read failed.
    Failed(Failure),
}

fn sequence(value: i64) -> Result<u64, Failure> {
    u64::try_from(value).map_err(|_| crate::error::internal("negative work item change sequence"))
}

/// Records a change inside the transaction that makes it, and prunes the oldest rows.
pub(crate) fn append(tx: &Transaction<'_>, item_id: &str, workspace_id: &str, kind: &str, at: SystemTime) -> Result<Change, Failure> {
    tx.execute(
        "INSERT INTO work_item_events (item_id, workspace_id, kind, at) VALUES (?1, ?2, ?3, ?4)",
        params![item_id, workspace_id, kind, millis(at)],
    )?;
    let sequence = sequence(tx.last_insert_rowid())?;
    tx.execute(
        "DELETE FROM work_item_events WHERE seq NOT IN (SELECT seq FROM work_item_events ORDER BY seq DESC LIMIT ?1)",
        [JOURNAL_RETENTION],
    )?;
    Ok(Change { sequence, item_id: item_id.to_owned(), workspace_id: workspace_id.to_owned(), kind: kind.to_owned(), at })
}

impl WorkItems {
    /// The items changed last and the journal position, from one read.
    pub async fn topic_snapshot(&self) -> Result<TopicSnapshot, Failure> {
        self.db(|parts, conn| {
            let access = Access::new(&parts.vault);
            let tx = conn.transaction().map_err(|err| db_error("begin work items snapshot", err))?;
            let last: Option<i64> = tx.query_row("SELECT MAX(seq) FROM work_item_events", [], |row| row.get(0))?;
            let rows = {
                let sql = format!("SELECT {ITEM_COLUMNS} FROM work_items ORDER BY updated_at DESC, item_id ASC LIMIT ?1");
                let mut statement = tx.prepare(&sql)?;
                let rows = statement.query_map([SNAPSHOT_MAX_ITEMS], |row| summary_row(row, !access.unlocked()))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            let items = hydrate(&tx, &access, rows)?;
            let sequence = sequence(last.unwrap_or(0))?;
            access.held(|| Ok(TopicSnapshot { items, sequence, vault_locked: !access.unlocked() }))
        })
        .await
    }

    /// Every change after `after`, oldest first.
    pub async fn changes_since(&self, after: u64) -> Result<Vec<Change>, ChangesError> {
        let Ok(after) = i64::try_from(after) else { return Ok(Vec::new()) };
        let changes = self
            .db(move |_, conn| {
                let tx = conn.transaction().map_err(|err| db_error("begin work items catch-up", err))?;
                let oldest: Option<i64> = tx.query_row("SELECT MIN(seq) FROM work_item_events", [], |row| row.get(0))?;
                if oldest.is_some_and(|oldest| after > 0 && after < oldest - 1) {
                    return Ok(None);
                }
                let mut statement =
                    tx.prepare("SELECT seq, item_id, workspace_id, kind, at FROM work_item_events WHERE seq > ?1 ORDER BY seq ASC")?;
                let rows = statement.query_map([after], |row| {
                    Ok(Change {
                        sequence: crate::read::unsigned(row, 0)?,
                        item_id: row.get(1)?,
                        workspace_id: row.get(2)?,
                        kind: row.get(3)?,
                        at: from_millis(row.get(4)?),
                    })
                })?;
                Ok(Some(rows.collect::<rusqlite::Result<Vec<_>>>()?))
            })
            .await
            .map_err(ChangesError::Failed)?;
        changes.ok_or(ChangesError::TooOld)
    }

    /// Records that the pull requests of an item were read again.
    pub async fn record_pr_updated(&self, item_id: &str) -> Result<(), Failure> {
        let item_id = item_id.to_owned();
        self.db(move |parts, conn| {
            let tx = conn.transaction().map_err(|err| db_error("begin record pr updated", err))?;
            let (workspace_id, _) = item_head(&tx, &item_id)?;
            let change = append(&tx, &item_id, &workspace_id, change_kind::PR_UPDATED, parts.clock.now())?;
            commit(tx)?;
            parts.events.changed(&change);
            Ok(())
        })
        .await
    }
}
