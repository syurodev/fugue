//! The latest snapshot of a Jira item. A newer one replaces it; at the same time only OAuth
//! replaces what a transcript said.

use fugue_storage::db_error;
use fugue_storage::rusqlite::{params, OptionalExtension, Transaction};

use crate::error::{invalid, not_found, Failure};
use crate::journal::{self, change_kind, Change};
use crate::links::find;
use crate::read::word;
use crate::records::Snapshot;
use crate::seal::Access;
use crate::snapshot::within_bounds;
use crate::store::{commit, WorkItems};
use crate::time::millis;
use crate::types::{Kind, LinkState, LinkTargetKind, SnapshotSource};

fn jira_workspace(tx: &Transaction<'_>, item_id: &str) -> Result<String, Failure> {
    let row = tx
        .query_row("SELECT kind, workspace_id FROM work_items WHERE item_id = ?1", [item_id], |row| {
            Ok((word(row, 0, Kind::parse)?, row.get::<_, String>(1)?))
        })
        .optional()?;
    match row {
        None => Err(not_found("work item not found")),
        Some((Kind::Local, _)) => Err(invalid("snapshots apply only to jira work items")),
        Some((Kind::Jira, workspace_id)) => Ok(workspace_id),
    }
}

/// Whether the row was written: an older snapshot, or an equally old one that may not replace
/// the stored one, is left out.
fn write_row(tx: &Transaction<'_>, item_id: &str, snapshot: &Snapshot, sealed: &[u8]) -> Result<bool, Failure> {
    let fetched = millis(snapshot.fetched_at);
    let current = tx
        .query_row("SELECT source, fetched_at FROM work_item_snapshots WHERE item_id = ?1", [item_id], |row| {
            Ok((word(row, 0, SnapshotSource::parse)?, row.get::<_, i64>(1)?))
        })
        .optional()?;
    let replaces = match current {
        None => true,
        Some((source, at)) => {
            fetched > at || (fetched == at && snapshot.source == SnapshotSource::OAuth && source == SnapshotSource::Transcript)
        }
    };
    if replaces {
        tx.execute(
            "INSERT INTO work_item_snapshots (item_id, source, status_name, status_category, fetched_at, sealed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (item_id) DO UPDATE SET source = excluded.source, status_name = excluded.status_name,
                 status_category = excluded.status_category, fetched_at = excluded.fetched_at, sealed = excluded.sealed",
            params![item_id, snapshot.source.as_str(), snapshot.status_name, snapshot.status_category.as_str(), fetched, sealed],
        )?;
    }
    Ok(replaces)
}

impl WorkItems {
    /// Seals and stores a snapshot, and moves the item to its status group.
    pub async fn upsert_snapshot(&self, item_id: &str, snapshot: Snapshot) -> Result<(), Failure> {
        self.store_snapshot(item_id, snapshot, None).await
    }

    /// [`WorkItems::upsert_snapshot`] of what a session read: nothing is written unless `session`
    /// is linked to the item as the write is made, and the vault has not been locked since the
    /// caller found it `under`.
    pub async fn upsert_snapshot_from(
        &self,
        item_id: &str,
        snapshot: Snapshot,
        session: &str,
        under: fugue_vault::Snapshot,
    ) -> Result<(), Failure> {
        self.store_snapshot(item_id, snapshot, Some((session.to_owned(), under))).await
    }

    async fn store_snapshot(
        &self,
        item_id: &str,
        snapshot: Snapshot,
        from: Option<(String, fugue_vault::Snapshot)>,
    ) -> Result<(), Failure> {
        if !within_bounds(&snapshot) {
            return Err(invalid("invalid snapshot"));
        }
        let item_id = item_id.to_owned();
        self.db(move |parts, conn| {
            let (session, access) = match from {
                Some((session, under)) => (Some(session), Access::under(parts, under)),
                None => (None, Access::new(parts)),
            };
            access.require_unlocked()?;
            let sealed = access.seal_snapshot(&item_id, &snapshot)?;
            let tx = conn.transaction().map_err(|err| db_error("begin upsert snapshot", err))?;
            let workspace_id = jira_workspace(&tx, &item_id)?;
            if let Some(session) = session {
                let link = find(&tx, &item_id, LinkTargetKind::Session, &session)?;
                if !link.is_some_and(|link| link.state == LinkState::Linked) {
                    return Ok(());
                }
            }
            let mut change: Option<Change> = None;
            if write_row(&tx, &item_id, &snapshot, &sealed)? {
                let now = parts.clock.now();
                tx.execute(
                    "UPDATE work_items SET status_category = ?1, updated_at = ?2, revision = revision + 1 WHERE item_id = ?3",
                    params![snapshot.status_category.as_str(), millis(now), item_id],
                )?;
                change = Some(journal::append(&tx, &item_id, &workspace_id, change_kind::SNAPSHOT_UPDATED, now)?);
            }
            access.held(|| commit(tx))?;
            if let Some(change) = change {
                parts.events.changed(&change);
            }
            Ok(())
        })
        .await
    }
}
