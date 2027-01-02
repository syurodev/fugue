//! The query history: one sealed entry per statement run, kept 30 days and at most 10,000 per
//! connection. Secrets are replaced in a statement before it is sealed.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use fugue_platform::errcode::{Code, Error};
use fugue_sqlclassify::{redact, Dialect};
use fugue_storage::db_error;
use fugue_storage::rusqlite::{params, Connection as Sqlite};
use fugue_vault::{RecordBinding, Snapshot, State, Vault};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::model::{Connection, Engine};
use crate::records::{self, commit_under, KEY_ID};
use crate::service::{locked, Database};
use crate::time::{from_millis, millis};
use crate::validate::lower;

/// How long an entry is kept.
pub const HISTORY_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// The most entries of one connection.
pub const HISTORY_MAX_ENTRIES: u32 = 10_000;
/// Where the statement of an entry is cut.
pub const MAX_HISTORY_SQL_BYTES: usize = 32 * 1024;
/// The most entries a list gives.
pub const MAX_HISTORY_LIST: usize = 500;
/// How often the retention is applied when nothing is written.
pub const HISTORY_PRUNE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// One statement that ran.
pub struct Run<'a> {
    pub sql: &'a str,
    pub started_at: SystemTime,
    pub duration: Duration,
    pub rows: i64,
    /// The code of its failure; empty when it succeeded.
    pub error_code: &'a str,
    /// `user`, or `agent`.
    pub by_agent: bool,
    /// Session that ran the statement (set on the agent path; empty for user runs and old entries).
    pub session_id: &'a str,
}

/// One stored entry. It has no `Debug`: the statement may name anything.
pub struct HistoryEntry {
    pub id: String,
    pub connection_id: String,
    pub sql: String,
    /// `sql` is only the start of the statement.
    pub sql_truncated: bool,
    /// Secrets of the statement were replaced before it was stored.
    pub redacted: bool,
    pub started_at: SystemTime,
    pub duration_ms: i64,
    pub rows: i64,
    pub error_code: String,
    pub source: String,
    /// Session that ran the statement; empty for user runs and legacy entries.
    pub session_id: String,
    /// Engine name recorded when the entry ran (`"postgres"`, `"mysql"`, or `""` for legacy entries).
    pub engine: String,
}

/// The sealed part of an entry.
#[derive(Serialize, Deserialize)]
struct Body {
    sql: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    truncated: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    redacted: bool,
    duration_ms: i64,
    rows: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    error_code: String,
    source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    session_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    engine: String,
}

/// The entries a page reads.
pub(crate) const HISTORY_PAGE: usize = 200;

/// Where a page ended: the time and id of its last row.
pub(crate) type Cursor = (i64, String);

struct Page {
    found: Vec<HistoryEntry>,
    /// An entry that does not open was left out.
    damaged: bool,
    /// `None` after the last page.
    next: Option<Cursor>,
}

/// At most `wanted` entries that hold `needle` (and match `session_filter`, when set) among the
/// next rows before `before`.
fn read_page(
    conn: &Sqlite,
    vault: &Vault,
    connection_id: &str,
    needle: &str,
    session_filter: Option<&str>,
    before: Option<Cursor>,
    wanted: usize,
) -> Result<Page, Error> {
    let failed = |e| db_error("list database history", e);
    let sql = "SELECT history_id, started_at, sealed_body FROM database_history WHERE connection_id = ?1 \
               AND (?2 IS NULL OR (started_at, history_id) < (?2, ?3)) ORDER BY started_at DESC, history_id DESC LIMIT ?4";
    let (before_ms, before_id) = before.unzip();
    let mut statement = conn.prepare(sql).map_err(failed)?;
    let mut rows =
        statement.query(params![connection_id, before_ms, before_id, i64::try_from(HISTORY_PAGE).unwrap_or(i64::MAX)]).map_err(failed)?;
    let mut page = Page { found: Vec::new(), damaged: false, next: None };
    let mut read = 0;
    while page.found.len() < wanted {
        let Some(row) = rows.next().map_err(failed)? else { break };
        let (id, started): (String, i64) = (row.get(0).map_err(failed)?, row.get(1).map_err(failed)?);
        let sealed: Vec<u8> = row.get(2).map_err(failed)?;
        read += 1;
        page.next = (read == HISTORY_PAGE).then(|| (started, id.clone()));
        match open_entry(vault, connection_id, id, started, &sealed) {
            Ok(entry)
                if session_filter.is_none_or(|sid| !sid.is_empty() && entry.session_id == sid)
                    && (needle.is_empty() || lower(&entry.sql).contains(needle)) =>
            {
                page.found.push(entry);
            }
            Ok(_) => {}
            Err(_) if vault.snapshot().state == State::Unlocked => page.damaged = true,
            Err(error) => return Err(error),
        }
    }
    Ok(page)
}

/// The record type carries the owner with its length.
fn record_type(connection_id: &str) -> String {
    format!("database_history:{}:{connection_id}", connection_id.len())
}

/// The statement as it may be stored: its secrets replaced, then cut.
fn stored_sql(engine: Engine, sql: &str) -> (String, bool, bool) {
    let dialect = match engine {
        Engine::Postgres => Dialect::Postgres,
        Engine::MySql => Dialect::MySql,
    };
    let looks_secret = |text: &str| !fugue_secrets::find(text).is_empty();
    let text = redact(sql, dialect, &looks_secret);
    let redacted = text != sql;
    let mut end = text.len().min(MAX_HISTORY_SQL_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text.get(..end).unwrap_or_default().to_owned(), end < text.len(), redacted)
}

/// Removes the entries past the age and those beyond the newest of a connection.
pub(crate) fn prune(conn: &Sqlite, connection_id: &str, now: SystemTime) -> Result<(), Error> {
    // The newest-N cut is one boundary row found on the index and a range delete below it. With at
    // most N entries there is no boundary row, the comparison is NULL and only the age counts.
    let sql = "DELETE FROM database_history WHERE connection_id = ?1 AND (started_at < ?2 \
               OR (started_at, history_id) < (SELECT started_at, history_id FROM database_history WHERE connection_id = ?1 \
               ORDER BY started_at DESC, history_id DESC LIMIT 1 OFFSET ?3))";
    conn.execute(sql, params![connection_id, cutoff(now), HISTORY_MAX_ENTRIES - 1]).map_err(|e| db_error("prune database history", e))?;
    Ok(())
}

fn cutoff(now: SystemTime) -> i64 {
    millis(now.checked_sub(HISTORY_MAX_AGE).unwrap_or(SystemTime::UNIX_EPOCH))
}

pub(crate) fn open_entry(vault: &Vault, connection_id: &str, id: String, started_ms: i64, sealed: &[u8]) -> Result<HistoryEntry, Error> {
    let record_type = record_type(connection_id);
    let binding = RecordBinding { record_type: &record_type, record_id: &id, key_id: KEY_ID };
    let plain = vault.open_record(binding, sealed).map_err(|e| Error::wrap(e.code(), "open database history", e))?;
    // Only the fact: the cause would quote the statement.
    let body: Body = serde_json::from_slice(plain.reveal()).map_err(|_| Error::new(Code::Internal, "decode database history"))?;
    Ok(HistoryEntry {
        id,
        connection_id: connection_id.to_owned(),
        sql: body.sql,
        sql_truncated: body.truncated,
        redacted: body.redacted,
        started_at: from_millis(started_ms),
        duration_ms: body.duration_ms,
        rows: body.rows,
        error_code: body.error_code,
        source: body.source,
        session_id: body.session_id,
        engine: body.engine,
    })
}

impl Database {
    /// Writes the entry of a statement that ran on `c` and applies the retention. A failure is
    /// logged by its code only: it does not fail the statement. It runs to its end also when the
    /// caller stops waiting.
    pub async fn record(self: &Arc<Self>, c: &Connection, run: Run<'_>) {
        let engine_name = match c.engine {
            Engine::Postgres => "postgres",
            Engine::MySql => "mysql",
        };
        let body = Body {
            sql: String::new(),
            truncated: false,
            redacted: false,
            duration_ms: i64::try_from(run.duration.as_millis()).unwrap_or(i64::MAX),
            rows: run.rows,
            error_code: run.error_code.to_owned(),
            source: if run.by_agent { "agent" } else { "user" }.to_owned(),
            session_id: run.session_id.to_owned(),
            engine: engine_name.to_owned(),
        };
        let this = Arc::clone(self);
        // The entry is written under the unlock of this call or not at all.
        let epoch = self.parts.vault.snapshot();
        let (engine, sql) = (c.engine, Zeroizing::new(run.sql.to_owned()));
        let (connection_id, started) = (c.id.clone(), run.started_at);
        let _admitted = match self.admit() {
            Ok(admitted) => admitted,
            Err(error) => return self.parts.host.warn("record database history", error.code()),
        };
        // The warning is the task's: a caller that stopped waiting does not lose it.
        let written = self.tasks.spawn(async move {
            // A long statement takes a while to read: not on the threads that serve calls.
            let stored = tokio::task::spawn_blocking(move || stored_sql(engine, &sql)).await;
            let entry = async {
                let (sql, truncated, redacted) = stored.map_err(|_| Error::new(Code::Internal, "redact database history"))?;
                this.insert_history(connection_id, started, Body { sql, truncated, redacted, ..body }, epoch).await
            };
            if let Err(error) = entry.await {
                this.parts.host.warn("record database history", error.code());
            }
        });
        if written.await.is_err() {
            self.parts.host.warn("record database history", Code::Internal);
        }
    }

    async fn insert_history(&self, connection_id: String, started: SystemTime, body: Body, epoch: Snapshot) -> Result<(), Error> {
        let id = self.new_id("create a history id")?;
        let plain = Zeroizing::new(serde_json::to_vec(&body).map_err(|_| Error::new(Code::Internal, "encode database history"))?);
        let record_type = record_type(&connection_id);
        let binding = RecordBinding { record_type: &record_type, record_id: &id, key_id: KEY_ID };
        let sealed = self.parts.vault.seal_record(binding, &plain).map_err(|e| Error::wrap(e.code(), "seal database history", e))?;
        let (vault, now) = (self.parts.vault.clone(), self.parts.clock.now());
        self.db(move |conn| {
            let tx = conn.transaction().map_err(|e| db_error("begin database history", e))?;
            let sql = "INSERT INTO database_history (history_id, connection_id, started_at, key_id, sealed_body) \
                       VALUES (?1, ?2, ?3, ?4, ?5)";
            tx.execute(sql, params![id, connection_id, millis(started), KEY_ID, sealed])
                .map_err(|e| db_error("insert database history", e))?;
            prune(&tx, &connection_id, now)?;
            commit_under(tx, &vault, &epoch, "commit database history")
        })
        .await
    }

    /// The newest entries of a connection whose SQL contains `search`, ignoring case, newest
    /// first and at most `limit` (500 when 0 or more).
    pub async fn list_history(
        &self,
        connection_id: &str,
        workspace_id: &str,
        search: &str,
        limit: usize,
    ) -> Result<Vec<HistoryEntry>, Error> {
        self.list_history_filtered(connection_id, workspace_id, search, limit, None).await
    }

    /// Like [`Self::list_history`], keeping only entries written by `session_id` while paging
    /// (never after taking a fixed window of newest rows). Empty `session_id` is refused so legacy
    /// and user entries never match.
    pub async fn list_history_own(
        &self,
        connection_id: &str,
        workspace_id: &str,
        session_id: &str,
        search: &str,
        limit: usize,
    ) -> Result<Vec<HistoryEntry>, Error> {
        if session_id.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "session id is required"));
        }
        self.list_history_filtered(connection_id, workspace_id, search, limit, Some(session_id)).await
    }

    async fn list_history_filtered(
        &self,
        connection_id: &str,
        workspace_id: &str,
        search: &str,
        limit: usize,
        session_filter: Option<&str>,
    ) -> Result<Vec<HistoryEntry>, Error> {
        let epoch = self.require_unlocked()?;
        let limit = if limit == 0 || limit > MAX_HISTORY_LIST { MAX_HISTORY_LIST } else { limit };
        let now = self.parts.clock.now();
        let (id, workspace_id, needle) = (connection_id.to_owned(), workspace_id.to_owned(), lower(search));
        let filter = session_filter.map(str::to_owned);
        let first = id.clone();
        self.db(move |conn| {
            records::load_visible(conn, &first, &workspace_id)?;
            prune(conn, &first, now)
        })
        .await?;
        let (mut found, mut damaged, mut before) = (Vec::new(), false, None);
        // In pages, so that a search of a long history does not hold the database thread.
        while found.len() < limit {
            let (vault, id, needle, filter) = (self.parts.vault.clone(), id.clone(), needle.clone(), filter.clone());
            let wanted = limit - found.len();
            let page = self.db(move |conn| read_page(conn, &vault, &id, &needle, filter.as_deref(), before, wanted)).await?;
            found.extend(page.found);
            damaged |= page.damaged;
            let Some(next) = page.next else { break };
            before = Some(next);
        }
        if damaged {
            self.parts.host.warn("open database history", Code::Internal);
        }
        // A lock during the reads refuses what they opened.
        self.parts.vault.with_unlocked(&epoch, || Ok(found)).map_err(|_| locked())
    }

    /// Deletes the history of a connection and says how many entries it was.
    pub async fn clear_history(self: &Arc<Self>, connection_id: &str, workspace_id: &str) -> Result<usize, Error> {
        let epoch = self.require_unlocked()?;
        let vault = self.parts.vault.clone();
        let (id, workspace_id) = (connection_id.to_owned(), workspace_id.to_owned());
        let this = Arc::clone(self);
        self.write(async move {
            this.db(move |conn| {
                let tx = conn.transaction().map_err(|e| db_error("begin clear database history", e))?;
                records::load_visible(&tx, &id, &workspace_id)?;
                let cleared = tx.execute("DELETE FROM database_history WHERE connection_id = ?1", [id]);
                let cleared = cleared.map_err(|e| db_error("clear database history", e))?;
                commit_under(tx, &vault, &epoch, "commit clear database history")?;
                Ok(cleared)
            })
            .await
        })
        .await
    }

    /// Applies the retention to every connection. It reads plain columns only, so it needs no
    /// vault. The host runs it at start, at each unlock and every [`HISTORY_PRUNE_EVERY`].
    pub async fn prune_history(&self) -> Result<(), Error> {
        let now = self.parts.clock.now();
        self.db(move |conn| {
            conn.execute("DELETE FROM database_history WHERE started_at < ?1", [cutoff(now)])
                .map_err(|e| db_error("prune old database history", e))?;
            let failed = |e| db_error("find long database history", e);
            let sql = "SELECT connection_id FROM database_history GROUP BY connection_id HAVING COUNT(*) > ?1";
            let long: Vec<String> = {
                let mut statement = conn.prepare(sql).map_err(failed)?;
                let rows = statement.query_map([HISTORY_MAX_ENTRIES], |row| row.get(0));
                rows.and_then(Iterator::collect).map_err(failed)?
            };
            long.iter().try_for_each(|id| prune(conn, id, now))
        })
        .await
    }
}
