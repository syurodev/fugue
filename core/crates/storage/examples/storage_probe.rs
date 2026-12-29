//! Drives the store for the Go tests that run both hosts on one data directory
//! (`cmd/fugue/contract_rust_storage_test.go`). Not part of the host.
//!
//! `storage_probe <data_dir>` opens the store, prints `generation <n>`, then runs one command per
//! line of stdin until it closes: `put <label> <body>` adds a workspace memory entry, `find
//! <word>` prints `found <label>` for each full-text match.
//!
//! `storage_probe <data_dir> mode <session> <mode> <at>` sets the approval mode of a session
//! beside a running host: without its lock, and without setting a journal mode, which the Go
//! store does as it opens and which a database with a write-ahead log in use refuses.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::SystemClock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_storage::rusqlite::Connection;
use fugue_storage::{db_error, Store, DB_FILE_NAME};

const CLOSE_DEADLINE: Duration = Duration::from_secs(10);

fn put(conn: &mut Connection, label: &str, body: &str) -> Result<(), Error> {
    let failed = |err| db_error("add an entry", err);
    let tx = conn.transaction().map_err(failed)?;
    tx.execute(
        "INSERT INTO workspace_memory_entries
           (id, workspace_id, kind, label, summary, body, author, verified, validity, revision, updated_at, fts_rowid)
         VALUES (?1, 'ws', 'note', ?1, '', ?2, 'agent', 0, 'valid', 1, 0,
           (SELECT COALESCE(MAX(fts_rowid), 0) + 1 FROM workspace_memory_entries))",
        [label, body],
    )
    .map_err(failed)?;
    tx.execute(
        "INSERT INTO workspace_memory_fts_words (rowid, label, keywords_json, summary, body)
         SELECT fts_rowid, label, keywords_json, summary, body FROM workspace_memory_entries WHERE id = ?1",
        [label],
    )
    .map_err(failed)?;
    tx.commit().map_err(failed)
}

fn find(conn: &mut Connection, word: &str) -> Result<Vec<String>, Error> {
    let failed = |err| db_error("search", err);
    let mut statement = conn
        .prepare(
            "SELECT e.label FROM workspace_memory_fts_words AS f
             JOIN workspace_memory_entries AS e ON e.fts_rowid = f.rowid
             WHERE workspace_memory_fts_words MATCH ?1 ORDER BY e.label",
        )
        .map_err(failed)?;
    let rows = statement.query_map([word], |row| row.get(0)).map_err(failed)?;
    rows.collect::<Result<_, _>>().map_err(failed)
}

fn migrations(conn: &mut Connection) -> Result<Vec<String>, Error> {
    let failed = |err| db_error("list the migrations", err);
    let mut statement =
        conn.prepare("SELECT version || ' ' || name || ' ' || applied_at FROM schema_migrations ORDER BY version").map_err(failed)?;
    let rows = statement.query_map([], |row| row.get(0)).map_err(failed)?;
    rows.collect::<Result<_, _>>().map_err(failed)
}

async fn run(data_dir: PathBuf) -> Result<(), Error> {
    let io = |err: std::io::Error| Error::wrap(Code::Internal, "probe stdio", err);
    let ids = UuidV7::new(Arc::new(SystemClock), Arc::new(OsRandom));
    let store = Store::open(&data_dir, &SystemClock, &ids)?;
    let mut out = std::io::stdout();
    writeln!(out, "generation {}", store.incarnation().lock_generation).map_err(io)?;
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(io)?;
        match line.split(' ').collect::<Vec<_>>()[..] {
            ["put", label, body] => {
                let (label, body) = (label.to_owned(), body.to_owned());
                store.call(move |conn| put(conn, &label, &body)).await?;
            }
            ["find", word] => {
                let word = word.to_owned();
                for label in store.call(move |conn| find(conn, &word)).await? {
                    writeln!(out, "found {label}").map_err(io)?;
                }
            }
            ["migrations"] => {
                for row in store.call(migrations).await? {
                    writeln!(out, "{row}").map_err(io)?;
                }
            }
            _ => return Err(Error::new(Code::InvalidArgument, "unknown probe command")),
        }
        writeln!(out, "ok").map_err(io)?;
    }
    store.close(CLOSE_DEADLINE).await
}

// Beside the host that holds the store and its lock, so not through `Store` (`clippy.toml`).
#[allow(clippy::disallowed_methods)]
fn set_mode(data_dir: &Path, session: &str, mode: &str, at: &str) -> Result<(), Error> {
    let failed = |err| db_error("set the approval mode", err);
    let conn = Connection::open(data_dir.join(DB_FILE_NAME)).map_err(failed)?;
    conn.busy_timeout(CLOSE_DEADLINE).map_err(failed)?;
    let update = "UPDATE vendor_sessions SET approval_mode=?2, policy_revision=policy_revision+1, updated_at=?3
                  WHERE session_id=?1 AND state <> 'closed'";
    match conn.execute(update, [session, mode, at]).map_err(failed)? {
        1 => Ok(()),
        _ => Err(Error::new(Code::FailedPrecondition, "no open session has that id")),
    }
}

fn main() -> ExitCode {
    fugue_platform::panics::install();
    let mut args = std::env::args_os().skip(1);
    let Some(data_dir) = args.next().map(PathBuf::from) else { return ExitCode::from(2) };
    let rest: Vec<String> = args.filter_map(|arg| arg.into_string().ok()).collect();
    let outcome = match rest.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => match tokio::runtime::Builder::new_current_thread().enable_time().build() {
            Ok(runtime) => runtime.block_on(run(data_dir)),
            Err(err) => Err(Error::wrap(Code::Internal, "start the runtime", err)),
        },
        ["mode", session, mode, at] => set_mode(&data_dir, session, mode, at),
        _ => return ExitCode::from(2),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(std::io::stderr(), "storage_probe: {err}");
            ExitCode::FAILURE
        }
    }
}
