//! The reads: one entry, the entries of a workspace, the revisions of an entry, and how many
//! entries wait for a person.

use std::collections::BTreeMap;

use fugue_storage::rusqlite::{params_from_iter, types::Value, Connection, OptionalExtension};

use crate::entry::{Author, Entry, Freshness, HistoryEntry, Kind, Operation, Validity};
use crate::error::{not_found, Failure};
use crate::freshness;
use crate::sql::{self, corrupt, EntryRow, COLUMNS};
use crate::store::{blocking, require, Memory};

/// Which entries of a workspace a listing returns.
#[derive(Debug, Clone, Default)]
pub struct ListFilter {
    /// The workspace.
    pub workspace_id: String,
    /// Only this kind.
    pub kind: Option<Kind>,
    /// Only verified or only unverified entries.
    pub verified: Option<bool>,
    /// Only this author.
    pub author: Option<Author>,
    /// Only this validity.
    pub validity: Option<Validity>,
}

impl Memory {
    /// The entry `id`.
    pub async fn get(&self, workspace_id: &str, id: &str) -> Result<Entry, Failure> {
        require(&[workspace_id, id], "workspace_id and id are required")?;
        let (workspace_id, id) = (workspace_id.to_owned(), id.to_owned());
        self.one(move |conn| sql::load(conn, &workspace_id, &id)).await
    }

    /// The valid entry with this label.
    pub async fn get_by_label(&self, workspace_id: &str, label: &str) -> Result<Entry, Failure> {
        require(&[workspace_id, label], "workspace_id and label are required")?;
        // Otherwise that an entry is found would tell that the value was guessed. It is looked for
        // all the same, so that the time does not tell it either.
        let hidden = self.hides(label);
        let (workspace_id, label) = (workspace_id.to_owned(), label.to_owned());
        let memory = self.clone();
        self.one(move |conn| {
            let sql = format!(
                "SELECT {COLUMNS} FROM workspace_memory_entries e \
                 WHERE e.workspace_id = ?1 AND e.label = ?2 AND e.validity = 'valid'"
            );
            let found = conn.query_row(&sql, [&workspace_id, &label], EntryRow::read).optional()?;
            // Asked again: what is protected may have changed while the database was.
            let hidden = hidden | memory.hides(&label);
            found.filter(|_| !hidden).ok_or_else(not_found)
        })
        .await
    }

    async fn one(&self, read: impl FnOnce(&Connection) -> Result<EntryRow, Failure> + Send + 'static) -> Result<Entry, Failure> {
        let row = self.db(move |_, conn| read(conn)).await?;
        let mut files = self.open_if(!row.anchors.is_empty(), &row.workspace_id).await;
        let memory = self.clone();
        blocking(move || {
            let mut entry = files.entry(row);
            memory.mask_entry(&mut entry);
            entry
        })
        .await
    }

    /// The entries `filter` selects, the last written first.
    pub async fn list(&self, filter: ListFilter) -> Result<Vec<Entry>, Failure> {
        require(&[&filter.workspace_id], "workspace_id is required")?;
        let workspace_id = filter.workspace_id.clone();
        let rows = self.db(move |_, conn| rows(conn, &filter)).await?;
        let mut files = self.open_if(rows.iter().any(|row| !row.anchors.is_empty()), &workspace_id).await;
        blocking(move || rows.into_iter().map(|row| files.entry(row)).collect()).await
    }

    /// Every revision of an entry, the oldest first. An unknown entry has none.
    pub async fn history(&self, workspace_id: &str, entry_id: &str) -> Result<Vec<HistoryEntry>, Failure> {
        require(&[workspace_id, entry_id], "workspace_id and entry_id are required")?;
        let (workspace_id, entry_id) = (workspace_id.to_owned(), entry_id.to_owned());
        self.db(move |_, conn| {
            let sql = "SELECT entry_id, workspace_id, kind, label, summary, body, keywords_json, anchors_json, author, verified, \
                       validity, invalid_reason, superseded_by, provenance_json, revision, written_at, history_id, op, session_id \
                       FROM workspace_memory_history WHERE workspace_id = ?1 AND entry_id = ?2 ORDER BY revision ASC";
            let mut statement = conn.prepare(sql)?;
            let found = statement.query_map([&workspace_id, &entry_id], |row| {
                let op: String = row.get(17)?;
                Ok(HistoryEntry {
                    history_id: row.get(16)?,
                    op: Operation::parse(&op).ok_or_else(|| corrupt(17))?,
                    session_id: row.get(18)?,
                    entry: freshness::entry(EntryRow::read(row)?, Vec::new(), Freshness::Unknown),
                })
            })?;
            Ok(found.collect::<Result<_, _>>()?)
        })
        .await
    }

    /// The valid, unverified entries of each workspace that has any.
    pub async fn unverified_counts(&self) -> Result<BTreeMap<String, u64>, Failure> {
        self.db(|_, conn| {
            let mut statement = conn.prepare(
                "SELECT workspace_id, COUNT(*) FROM workspace_memory_entries \
                 WHERE validity = 'valid' AND verified = 0 GROUP BY workspace_id",
            )?;
            let found = statement.query_map([], |row| Ok((row.get(0)?, row.get::<_, i64>(1)?.unsigned_abs())))?;
            Ok(found.collect::<Result<_, _>>()?)
        })
        .await
    }
}

/// The rows a filter selects, in listing order.
pub(crate) fn rows(conn: &Connection, filter: &ListFilter) -> Result<Vec<EntryRow>, Failure> {
    let mut sql = format!("SELECT {COLUMNS} FROM workspace_memory_entries e WHERE e.workspace_id = ?");
    let mut values = vec![Value::Text(filter.workspace_id.clone())];
    let words = [
        ("kind", filter.kind.map(Kind::as_str)),
        ("author", filter.author.map(Author::as_str)),
        ("validity", filter.validity.map(Validity::as_str)),
    ];
    for (column, word) in words {
        if let Some(word) = word {
            sql.push_str(&format!(" AND e.{column} = ?"));
            values.push(Value::Text(word.to_owned()));
        }
    }
    if let Some(verified) = filter.verified {
        sql.push_str(" AND e.verified = ?");
        values.push(Value::Integer(i64::from(verified)));
    }
    let mut statement = conn.prepare(&sql)?;
    let found = statement.query_map(params_from_iter(values), EntryRow::read)?;
    let mut found: Vec<EntryRow> = found.collect::<Result<_, _>>()?;
    // Sorted here: SQLite writes a large sort, the stored text in it, to a temporary file.
    found.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
    Ok(found)
}

/// The entries of `ids` that are no longer valid.
pub(crate) fn old_by_id(conn: &Connection, workspace_id: &str, ids: &[String]) -> Result<Vec<EntryRow>, Failure> {
    let asked = vec!["?"; ids.len()].join(", ");
    let sql = format!(
        "SELECT {COLUMNS} FROM workspace_memory_entries e WHERE e.workspace_id = ? AND e.validity != 'valid' AND e.id IN ({asked})"
    );
    let mut statement = conn.prepare(&sql)?;
    let values = std::iter::once(workspace_id).chain(ids.iter().map(String::as_str));
    let found = statement.query_map(params_from_iter(values), EntryRow::read)?;
    Ok(found.collect::<Result<_, _>>()?)
}
