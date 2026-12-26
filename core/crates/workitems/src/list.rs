//! Pages of items, the lookups by key and the board of a workspace.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use fugue_storage::db_error;
use fugue_storage::rusqlite::{self, params, Connection, OptionalExtension};
use serde::Deserialize;

use crate::detect::{project_from_key, KnownProjects};
use crate::error::{invalid, not_found, Failure};
use crate::gojson;
use crate::input::{ListFilter, ListPage, ListView};
use crate::read::{load_snapshot, summary_row, unsigned, ITEM_COLUMNS};
use crate::records::{Board, WorkItemSummary};
use crate::seal::{self, Access};
use crate::store::WorkItems;
use crate::time::millis;
use crate::types::{Kind, DEFAULT_LIST_LIMIT, MAX_ID_BYTES};

/// Room for the longest cursor this store writes.
const MAX_CURSOR_BYTES: usize = 3 * MAX_ID_BYTES;

/// An item found by its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemRef {
    /// The item.
    pub item_id: String,
    /// The workspace it was made in.
    pub workspace_id: String,
    /// The Jira site; empty for a local item.
    pub external_site: String,
}

#[derive(Default, Deserialize)]
pub(crate) struct Cursor {
    #[serde(default, rename = "u")]
    pub(crate) updated_at_ms: i64,
    #[serde(default, rename = "i")]
    pub(crate) item_id: String,
}

pub(crate) fn decode_cursor(token: &str) -> Result<Cursor, Failure> {
    let bad = || invalid("invalid cursor");
    if token.len() > MAX_CURSOR_BYTES {
        return Err(bad());
    }
    let raw = URL_SAFE_NO_PAD.decode(token).map_err(|_| bad())?;
    let cursor: Cursor = serde_json::from_slice(&raw).map_err(|_| bad())?;
    match cursor.item_id.is_empty() {
        true => Err(bad()),
        false => Ok(cursor),
    }
}

/// Fills the title or snapshot of rows read while unlocked.
pub(crate) fn hydrate(
    conn: &Connection,
    access: &Access<'_>,
    rows: Vec<(WorkItemSummary, Vec<u8>)>,
) -> Result<Vec<WorkItemSummary>, Failure> {
    let mut items = Vec::with_capacity(rows.len());
    for (mut item, sealed_title) in rows {
        if access.unlocked() {
            match item.kind {
                Kind::Local => item.title = access.open(seal::item(&item.item_id), &sealed_title)?,
                Kind::Jira => item.snapshot = load_snapshot(conn, access, &item.item_id)?,
            }
        }
        items.push(item);
    }
    Ok(items)
}

impl WorkItems {
    /// One page of the items `filter` matches. While the vault is locked only metadata is read.
    pub async fn list_work_items_page(&self, filter: ListFilter) -> Result<ListPage, Failure> {
        let cursor = match filter.cursor.is_empty() {
            true => Cursor::default(),
            false => decode_cursor(&filter.cursor)?,
        };
        let limit = match filter.limit {
            0 => DEFAULT_LIST_LIMIT,
            limit => limit.min(DEFAULT_LIST_LIMIT),
        };
        self.db(move |parts, conn| {
            let access = Access::new(&parts.vault);
            let tx = conn.transaction().map_err(|err| db_error("begin list work items", err))?;
            let sql = format!(
                "SELECT {ITEM_COLUMNS} FROM work_items
                 WHERE (?1 = '' OR workspace_id = ?1)
                   AND (?2 != 0 OR archived_at IS NULL)
                   AND (?3 = '' OR status_category = ?3)
                   AND (?4 = 0 OR kind = 'local' OR EXISTS (
                       SELECT 1 FROM work_item_links l WHERE l.item_id = work_items.item_id AND l.state = 'linked'))
                   AND (?5 = 0 OR updated_at < ?6 OR (updated_at = ?6 AND item_id > ?7))
                 ORDER BY updated_at DESC, item_id ASC
                 LIMIT ?8"
            );
            let mut rows = {
                let mut statement = tx.prepare(&sql)?;
                let values = params![
                    filter.workspace_id,
                    filter.include_archived,
                    filter.status_category.map_or("", |status| status.as_str()),
                    filter.view == ListView::Mine,
                    !filter.cursor.is_empty(),
                    cursor.updated_at_ms,
                    cursor.item_id,
                    i64::try_from(limit + 1).unwrap_or(i64::MAX),
                ];
                let rows = statement.query_map(values, |row| summary_row(row, !access.unlocked()))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            let more = rows.len() > limit;
            rows.truncate(limit);
            let next_cursor = match rows.last() {
                Some((last, _)) if more => URL_SAFE_NO_PAD.encode(gojson::cursor(millis(last.updated_at), &last.item_id)),
                _ => String::new(),
            };
            let items = hydrate(&tx, &access, rows)?;
            access.held(|| Ok(ListPage { items, next_cursor }))
        })
        .await
    }

    /// The local items with the key `board_key`, of one workspace or, with an empty id, of all.
    pub async fn find_local_by_key(&self, workspace_id: &str, board_key: &str) -> Result<Vec<ItemRef>, Failure> {
        let (workspace_id, board_key) = (workspace_id.to_owned(), board_key.trim().to_owned());
        if board_key.is_empty() {
            return Ok(Vec::new());
        }
        self.db(move |_, conn| {
            let mut statement = conn.prepare(
                "SELECT item_id, workspace_id, '' FROM work_items
                 WHERE kind = 'local' AND board_key = ?1 AND (?2 = '' OR workspace_id = ?2)",
            )?;
            let rows = statement.query_map(params![board_key, workspace_id], item_ref)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .await
    }

    /// The Jira items with the key `key`, on any site.
    pub async fn find_jira_by_key(&self, key: &str) -> Result<Vec<ItemRef>, Failure> {
        let key = key.trim().to_owned();
        if key.is_empty() {
            return Ok(Vec::new());
        }
        self.db(move |_, conn| {
            let mut statement =
                conn.prepare("SELECT item_id, workspace_id, external_site FROM work_items WHERE kind = 'jira' AND external_key = ?1")?;
            let rows = statement.query_map([key], item_ref)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .await
    }

    /// The `configured` projects and the projects of the Jira items in the store.
    pub async fn known_projects(&self, configured: &[String]) -> Result<KnownProjects, Failure> {
        let mut known = KnownProjects::new(configured.iter().map(String::as_str));
        self.db(move |_, conn| {
            let mut statement = conn.prepare("SELECT DISTINCT external_key FROM work_items WHERE kind = 'jira' AND external_key != ''")?;
            for key in statement.query_map([], |row| row.get::<_, String>(0))? {
                known.add(project_from_key(&key?));
            }
            Ok(known)
        })
        .await
    }

    /// The key numbering of a workspace.
    pub async fn get_board(&self, workspace_id: &str) -> Result<Board, Failure> {
        let workspace_id = workspace_id.to_owned();
        self.db(move |_, conn| {
            let board = conn
                .query_row(
                    "SELECT workspace_id, key_prefix, next_number, revision FROM work_item_boards WHERE workspace_id = ?1",
                    [workspace_id],
                    |row| {
                        let (workspace_id, key_prefix) = (row.get(0)?, row.get(1)?);
                        Ok(Board { workspace_id, key_prefix, next_number: row.get(2)?, revision: unsigned(row, 3)? })
                    },
                )
                .optional()?;
            board.ok_or_else(|| not_found("work item board not found"))
        })
        .await
    }
}

fn item_ref(row: &rusqlite::Row<'_>) -> rusqlite::Result<ItemRef> {
    Ok(ItemRef { item_id: row.get(0)?, workspace_id: row.get(1)?, external_site: row.get(2)? })
}
