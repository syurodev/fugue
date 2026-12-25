//! Drives the store for the Go tests that run both hosts on one data directory
//! (`cmd/fugue/contract_rust_storage_test.go`). Not part of the host.
//!
//! `storage_probe <data_dir>` opens the store, prints `generation <n>`, then runs one command per
//! line of stdin until it closes: `put <label> <body>` adds a workspace memory entry, `find
//! <word>` prints `found <label>` for each full-text match.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::SystemClock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_storage::rusqlite::Connection;
use fugue_storage::{db_error, Store};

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

fn main() -> ExitCode {
    fugue_platform::panics::install();
    let Some(data_dir) = std::env::args_os().nth(1) else { return ExitCode::from(2) };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build();
    let outcome = match runtime {
        Ok(runtime) => runtime.block_on(run(PathBuf::from(data_dir))),
        Err(err) => Err(Error::wrap(Code::Internal, "start the runtime", err)),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(std::io::stderr(), "storage_probe: {err}");
            ExitCode::FAILURE
        }
    }
}
