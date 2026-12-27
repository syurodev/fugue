//! The rows of `workspace_memory_entries` and `workspace_memory_history` and the two full-text
//! indexes. The statements are the Go host's: both hosts write one database. The indexes hold the
//! valid entries only, and change in the transaction of their row.

use fugue_storage::rusqlite::types::Type;
use fugue_storage::rusqlite::{self, params, Connection, OptionalExtension, Row};

use crate::entry::{Anchor, Author, Kind, Operation, Provenance, Validity};
use crate::error::{label_taken, not_found, Failure};
use crate::gojson;

/// The columns [`EntryRow::read`] reads, from a table named `e`.
pub(crate) const COLUMNS: &str = "e.id, e.workspace_id, e.kind, e.label, e.summary, e.body, e.keywords_json, e.anchors_json, e.author, \
e.verified, e.validity, e.invalid_reason, e.superseded_by, e.provenance_json, e.revision, e.updated_at";

const INDEXES: [&str; 2] = ["workspace_memory_fts_words", "workspace_memory_fts_trigram"];

/// One stored entry.
#[derive(Clone, Hash)]
pub(crate) struct EntryRow {
    pub(crate) id: String,
    pub(crate) workspace_id: String,
    pub(crate) kind: Kind,
    pub(crate) label: String,
    pub(crate) summary: String,
    pub(crate) body: String,
    pub(crate) keywords: Vec<String>,
    pub(crate) anchors: Vec<Anchor>,
    pub(crate) author: Author,
    pub(crate) verified: bool,
    pub(crate) validity: Validity,
    pub(crate) invalid_reason: String,
    pub(crate) superseded_by: String,
    pub(crate) provenance: Provenance,
    pub(crate) revision: u64,
    pub(crate) updated_at: i64,
}

/// A stored value that no host writes. The value is not part of the error.
pub(crate) fn corrupt(at: usize) -> rusqlite::Error {
    rusqlite::Error::InvalidColumnType(at, "workspace memory column".to_owned(), Type::Text)
}

fn word<T>(row: &Row<'_>, at: usize, parse: fn(&str) -> Option<T>) -> rusqlite::Result<T> {
    let text: String = row.get(at)?;
    parse(&text).ok_or_else(|| corrupt(at))
}

impl EntryRow {
    /// Reads [`COLUMNS`] from `row`, starting at column `from`.
    pub(crate) fn read_at(row: &Row<'_>, from: usize) -> rusqlite::Result<Self> {
        let text = |at: usize| row.get::<_, String>(from + at);
        let (keywords, anchors, provenance) = gojson::decode(&text(6)?, &text(7)?, &text(13)?).map_err(|_| corrupt(from + 6))?;
        Ok(Self {
            id: text(0)?,
            workspace_id: text(1)?,
            kind: word(row, from + 2, Kind::parse)?,
            label: text(3)?,
            summary: text(4)?,
            body: text(5)?,
            keywords,
            anchors,
            author: word(row, from + 8, Author::parse)?,
            verified: row.get::<_, i64>(from + 9)? != 0,
            validity: word(row, from + 10, Validity::parse)?,
            invalid_reason: text(11)?,
            superseded_by: text(12)?,
            provenance,
            revision: u64::try_from(row.get::<_, i64>(from + 14)?).map_err(|_| corrupt(from + 14))?,
            updated_at: row.get(from + 15)?,
        })
    }

    pub(crate) fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Self::read_at(row, 0)
    }
}

/// The entry `id` of the workspace.
pub(crate) fn find(conn: &Connection, workspace_id: &str, id: &str) -> Result<Option<EntryRow>, Failure> {
    let sql = format!("SELECT {COLUMNS} FROM workspace_memory_entries e WHERE e.workspace_id = ?1 AND e.id = ?2");
    Ok(conn.query_row(&sql, [workspace_id, id], EntryRow::read).optional()?)
}

pub(crate) fn load(conn: &Connection, workspace_id: &str, id: &str) -> Result<EntryRow, Failure> {
    find(conn, workspace_id, id)?.ok_or_else(not_found)
}

/// A second valid entry with a label is what the unique index refuses.
fn taken(err: rusqlite::Error) -> Failure {
    match &err {
        rusqlite::Error::SqliteFailure(_, Some(message)) if message.contains("UNIQUE constraint failed") => label_taken(),
        _ => err.into(),
    }
}

pub(crate) fn insert(conn: &Connection, row: &EntryRow) -> Result<(), Failure> {
    let fts_rowid: i64 = conn.query_row("SELECT COALESCE(MAX(fts_rowid), 0) + 1 FROM workspace_memory_entries", [], |r| r.get(0))?;
    insert_at(conn, row, fts_rowid)
}

fn insert_at(conn: &Connection, row: &EntryRow, fts_rowid: i64) -> Result<(), Failure> {
    let mut statement = conn.prepare_cached(
        "INSERT INTO workspace_memory_entries (id, workspace_id, fts_rowid, kind, label, summary, body, keywords_json, \
         anchors_json, author, verified, validity, invalid_reason, superseded_by, provenance_json, revision, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
    )?;
    statement
        .execute(params![
            row.id,
            row.workspace_id,
            fts_rowid,
            row.kind.as_str(),
            row.label,
            row.summary,
            row.body,
            gojson::keywords(&row.keywords),
            gojson::anchors(&row.anchors),
            row.author.as_str(),
            row.verified,
            row.validity.as_str(),
            row.invalid_reason,
            row.superseded_by,
            gojson::provenance(&row.provenance),
            row.revision as i64,
            row.updated_at,
        ])
        .map_err(taken)?;
    Ok(())
}

/// [`insert`] and [`index`] for a database that is filled once, with the place in the index given
/// by the caller. Each index takes the row as one statement of values, so that FTS5 collects the
/// words of many rows: what `index` runs selects the row, and FTS5 writes each such statement out
/// on its own.
pub(crate) fn fill(conn: &Connection, row: &EntryRow, fts_rowid: i64) -> Result<(), Failure> {
    insert_at(conn, row, fts_rowid)?;
    let keywords = gojson::keywords(&row.keywords);
    for table in INDEXES {
        let sql = format!("INSERT INTO {table}(rowid, label, keywords_json, summary, body) VALUES (?1, ?2, ?3, ?4, ?5)");
        conn.prepare_cached(&sql)?.execute(params![fts_rowid, row.label, keywords, row.summary, row.body])?;
    }
    Ok(())
}

/// Takes out what [`fill`] put in.
pub(crate) fn drop_filled(conn: &Connection, entry_id: &str, fts_rowid: i64) -> Result<(), Failure> {
    for table in INDEXES {
        conn.prepare_cached(&format!("DELETE FROM {table} WHERE rowid = ?1"))?.execute([fts_rowid])?;
    }
    conn.prepare_cached("DELETE FROM workspace_memory_entries WHERE id = ?1")?.execute([entry_id])?;
    Ok(())
}

pub(crate) fn update(conn: &Connection, row: &EntryRow) -> Result<(), Failure> {
    conn.execute(
        "UPDATE workspace_memory_entries SET kind = ?1, label = ?2, summary = ?3, body = ?4, keywords_json = ?5, \
         anchors_json = ?6, author = ?7, verified = ?8, validity = ?9, invalid_reason = ?10, superseded_by = ?11, \
         provenance_json = ?12, revision = ?13, updated_at = ?14 WHERE workspace_id = ?15 AND id = ?16",
        params![
            row.kind.as_str(),
            row.label,
            row.summary,
            row.body,
            gojson::keywords(&row.keywords),
            gojson::anchors(&row.anchors),
            row.author.as_str(),
            row.verified,
            row.validity.as_str(),
            row.invalid_reason,
            row.superseded_by,
            gojson::provenance(&row.provenance),
            row.revision as i64,
            row.updated_at,
            row.workspace_id,
            row.id,
        ],
    )
    .map_err(taken)?;
    Ok(())
}

pub(crate) fn record(conn: &Connection, op: Operation, row: &EntryRow, session_id: &str) -> Result<(), Failure> {
    conn.execute(
        "INSERT INTO workspace_memory_history (entry_id, workspace_id, revision, op, kind, label, summary, body, \
         keywords_json, anchors_json, author, verified, validity, invalid_reason, superseded_by, provenance_json, \
         session_id, written_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
        params![
            row.id,
            row.workspace_id,
            row.revision as i64,
            op.as_str(),
            row.kind.as_str(),
            row.label,
            row.summary,
            row.body,
            gojson::keywords(&row.keywords),
            gojson::anchors(&row.anchors),
            row.author.as_str(),
            row.verified,
            row.validity.as_str(),
            row.invalid_reason,
            row.superseded_by,
            gojson::provenance(&row.provenance),
            session_id,
            row.updated_at,
        ],
    )?;
    Ok(())
}

/// Adds the stored text of the entry to both indexes.
pub(crate) fn index(conn: &Connection, entry_id: &str) -> Result<(), Failure> {
    for table in INDEXES {
        let sql = format!(
            "INSERT INTO {table}(rowid, label, keywords_json, summary, body) \
             SELECT fts_rowid, label, keywords_json, summary, body FROM workspace_memory_entries WHERE id = ?1"
        );
        conn.execute(&sql, [entry_id])?;
    }
    Ok(())
}

/// Takes the entry out of both indexes, if it is in them. Call it before the row changes.
pub(crate) fn unindex(conn: &Connection, workspace_id: &str, entry_id: &str) -> Result<(), Failure> {
    let (rowid, validity): (i64, String) = conn.query_row(
        "SELECT fts_rowid, validity FROM workspace_memory_entries WHERE workspace_id = ?1 AND id = ?2",
        [workspace_id, entry_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if validity != Validity::Valid.as_str() {
        return Ok(());
    }
    for table in INDEXES {
        conn.execute(&format!("DELETE FROM {table} WHERE rowid = ?1"), [rowid])?;
    }
    Ok(())
}
