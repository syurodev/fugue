//! The forward-only schema migrations of `internal/storage/migrations`, recorded in the
//! `schema_migrations` table the Go host reads and writes.

use std::fmt;

use fugue_platform::clock::{rfc3339_utc, Clock};
use fugue_platform::errcode::{Code, Error};
use include_dir::{include_dir, Dir};
use rusqlite::{params, Connection, TransactionBehavior};

use crate::error::db_error;

static MIGRATIONS: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../../../internal/storage/migrations");

/// The cause of the error for a database that records more migrations than this binary knows, or
/// different ones. Nothing is written to it; the way out is a newer Fugue.
#[derive(Debug, Clone, Copy)]
pub struct SchemaUnsupported;

impl fmt::Display for SchemaUnsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("data directory schema is not supported by this Fugue")
    }
}

impl std::error::Error for SchemaUnsupported {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Migration<'a> {
    pub(crate) version: u32,
    pub(crate) name: &'a str,
    pub(crate) sql: &'a str,
}

/// The built-in migrations in ascending version order.
pub(crate) fn built_in() -> Result<Vec<Migration<'static>>, Error> {
    let mut migrations = Vec::new();
    for file in MIGRATIONS.files() {
        let file_name = file.path().to_str().unwrap_or_default();
        let Some(stem) = file_name.strip_suffix(".sql") else { continue };
        let sql = file.contents_utf8().ok_or_else(|| invalid(format!("migration {stem} is not UTF-8")))?;
        migrations.push(parse(stem, sql)?);
    }
    validate(&mut migrations)?;
    Ok(migrations)
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(Code::InvalidArgument, message)
}

/// Reads `<version>_<name>` and the statements of one migration file.
pub(crate) fn parse<'a>(stem: &'a str, sql: &'a str) -> Result<Migration<'a>, Error> {
    let (version, name) = stem.split_once('_').ok_or_else(|| invalid(format!("migration {stem} must be named <version>_<name>.sql")))?;
    let version = version.parse().ok().filter(|&number| number > 0);
    let version = version.ok_or_else(|| invalid(format!("migration {stem} has no positive version")))?;
    Ok(Migration { version, name: name.trim(), sql: sql.trim() })
}

/// Sorts the list and requires versions 1, 2, 3, ... with a name and statements each.
pub(crate) fn validate(migrations: &mut [Migration<'_>]) -> Result<(), Error> {
    if migrations.is_empty() {
        return Err(invalid("migration list is empty"));
    }
    migrations.sort_by_key(|migration| migration.version);
    for (expected, migration) in (1..).zip(migrations.iter()) {
        if migration.version != expected {
            return Err(invalid(format!("migrations must be contiguous from 1: version {} at position {expected}", migration.version)));
        }
        if migration.name.is_empty() || migration.sql.is_empty() {
            return Err(invalid(format!("migration {} has an empty name or no SQL", migration.version)));
        }
    }
    Ok(())
}

/// Checks what the database has applied against `migrations` and applies the rest, each in a
/// transaction of its own.
pub(crate) fn run(conn: &mut Connection, clock: &dyn Clock, migrations: &[Migration<'_>]) -> Result<(), Error> {
    ensure_table(conn, migrations)?;
    let applied = read_applied(conn)?;
    if applied.len() > migrations.len() {
        let message = format!("database has {} applied migrations, this binary knows {}", applied.len(), migrations.len());
        return Err(unsupported(message));
    }
    for ((version, name), expected) in applied.iter().zip(migrations) {
        // The recorded name is row content and stays out of the message.
        if *version != i64::from(expected.version) || name != expected.name {
            return Err(unsupported(format!("applied migration does not match migration {} ({})", expected.version, expected.name)));
        }
    }
    for migration in &migrations[applied.len()..] {
        apply(conn, clock, migration)?;
    }
    Ok(())
}

fn unsupported(message: String) -> Error {
    Error::wrap(Code::FailedPrecondition, message, SchemaUnsupported)
}

/// Creates `schema_migrations` from the first statement of the first migration, so its definition
/// stays in the SQL files.
fn ensure_table(conn: &Connection, migrations: &[Migration<'_>]) -> Result<(), Error> {
    let bootstrap = migrations.first().and_then(|first| first.sql.split_once(';'));
    let (statement, _) = bootstrap.ok_or_else(|| Error::new(Code::Internal, "bootstrap migration has no statement"))?;
    conn.execute_batch(statement).map_err(|err| db_error("ensure the schema_migrations table", err))
}

fn read_applied(conn: &Connection) -> Result<Vec<(i64, String)>, Error> {
    let failed = |err| db_error("read schema_migrations", err);
    let mut statement = conn.prepare("SELECT version, name FROM schema_migrations ORDER BY version ASC").map_err(failed)?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).map_err(failed)?;
    rows.collect::<Result<_, _>>().map_err(failed)
}

fn apply(conn: &mut Connection, clock: &dyn Clock, migration: &Migration<'_>) -> Result<(), Error> {
    let failed = |err| {
        let cause = db_error("apply a migration", err);
        Error::wrap(Code::Internal, format!("migration {} ({})", migration.version, migration.name), cause)
    };
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(failed)?;
    tx.execute_batch(migration.sql).map_err(failed)?;
    tx.execute(
        "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
        params![migration.version, migration.name, rfc3339_utc(clock.now())],
    )
    .map_err(failed)?;
    tx.commit().map_err(failed)
}
