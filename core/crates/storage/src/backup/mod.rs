//! The copy taken before a Rust host writes to data that another host, the Go one, wrote last.
//!
//! `<data_dir>/backups/pre-rust-<number>-<incarnation>` holds `fugue.db` and the accepted
//! configuration copies of the workspaces, as they were before the first write. A file in
//! `backups` records which starts were Rust hosts, so a copy is made each time the directory
//! changes hands from the Go host and not at every start. The first copy and the two newest are
//! kept. Nothing is encrypted or decrypted on the way: what is sealed in the source is sealed in
//! the copy.
//!
//! Not copied: the vendor homes (their logins rotate, and a second copy of a token is a second
//! place to lose it), the turn snapshots, the logs, and what lives in the user's Fugue home. A
//! Rust host does rewrite `fugue.toml` there, and deleting a workspace removes its directory: a
//! restore brings neither back. It also writes and cleans the turn snapshots: nothing the database
//! holds points into them, so a copy and a restore leave them where they are.

mod files;
mod restore;

use std::path::{Path, PathBuf};

use fugue_platform::errcode::{Code, Error};
use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::datadir::DataDir;
use crate::error::db_error;
use crate::DB_FILE_NAME;

pub(crate) use restore::recover;
pub use restore::{list_backups, restore_backup, restore_unfinished, Backup};
#[cfg(test)]
pub(crate) use restore::{restore_on, restore_stopping, Step};

/// The directory of the copies, inside the data directory.
pub const BACKUPS_DIR: &str = "backups";
const PREFIX: &str = "pre-rust-";
/// The name under which a copy is put together.
const PARTIAL: &str = ".partial";
const RUST_HOSTS: &str = "rust-hosts";
/// Copies kept besides the first one.
const KEPT_NEWEST: usize = 2;
/// Rust starts remembered. Only the last one that wrote is ever looked for; the rest cover starts
/// that stopped between their record and their first write.
const REMEMBERED: usize = 16;
/// An owner that cannot be named: it matches no record and no earlier copy.
const UNKNOWN_OWNER: &str = "unknown";
/// The files SQLite keeps beside a database.
const SIDECARS: [&str; 3] = ["-journal", "-wal", "-shm"];
/// Kept free beside the copy, for what SQLite writes while it copies.
const SPARE: u64 = 16 << 20;

/// The bytes free on the disk of a directory.
pub(crate) type FreeSpace<'a> = &'a dyn Fn(&Path) -> Result<u64, Error>;

/// What the copy needs from the host that takes it.
pub(crate) struct Surroundings<'a> {
    /// Says one line to whoever waits for the host: a copy can take minutes.
    pub say: &'a dyn Fn(&str),
    pub free: FreeSpace<'a>,
}

impl<'a> Surroundings<'a> {
    pub(crate) fn of_disk(say: &'a dyn Fn(&str)) -> Self {
        Self { say, free: &files::free_space }
    }
}

/// Makes sure what the last host left in `db` is kept, before this one, named `incarnation`,
/// writes anything. Called with the data directory locked and the database not yet configured or
/// migrated. It fails when the copy cannot be made or does not check out, and nothing of the data
/// has been changed then.
pub(crate) fn before_first_write(dir: &DataDir, db: &Connection, incarnation: &str, around: &Surroundings<'_>) -> Result<(), Error> {
    let owner = last_owner(db)?;
    let backups = dir.path().join(BACKUPS_DIR);
    files::private_dir(&backups)?;
    let record = backups.join(RUST_HOSTS);
    // A record that cannot be read names nobody: that costs a copy, never loses one.
    let mut hosts: Vec<String> = files::read_regular(&record).ok().flatten().map(lines).unwrap_or_default();
    if let Some(owner) = owner {
        if !hosts.contains(&owner) {
            match entries(&backups, PREFIX)?.into_iter().find(|(_, name)| owner != UNKNOWN_OWNER && owner_of(name) == Some(&owner)) {
                Some((_, name)) => check(&backups.join(name).join(DB_FILE_NAME))?,
                None => make(dir, db, &backups, &owner, around)?,
            }
        }
    }
    hosts.push(incarnation.to_owned());
    let skipped = hosts.len().saturating_sub(REMEMBERED);
    files::replace(&record, hosts[skipped..].join("\n").as_bytes())
}

fn lines(raw: Vec<u8>) -> Vec<String> {
    String::from_utf8_lossy(&raw).lines().map(str::to_owned).collect()
}

/// The incarnation of the host that wrote `db` last; `None` for a database that holds nothing yet.
fn last_owner(db: &Connection) -> Result<Option<String>, Error> {
    let failed = |err| db_error("read who wrote the database last", err);
    let count = |sql: &str| db.query_row(sql, [], |row| row.get::<_, i64>(0)).map_err(failed);
    if count("SELECT count(*) FROM sqlite_schema")? == 0 {
        return Ok(None);
    }
    let mut owner = None;
    if count("SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = 'exec_host'")? > 0 {
        let read = db.query_row("SELECT incarnation_id FROM exec_host WHERE singleton = 1", [], |row| row.get::<_, String>(0));
        owner = read.optional().map_err(failed)?;
    }
    // It becomes part of a file name.
    let plain = |id: &String| !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    Ok(Some(owner.filter(plain).unwrap_or_else(|| UNKNOWN_OWNER.to_owned())))
}

/// The directories of `backups` named `<prefix><number>-...`, oldest first.
fn entries(backups: &Path, prefix: &str) -> Result<Vec<(u64, String)>, Error> {
    let mut found: Vec<(u64, String)> = files::directories(backups)?
        .into_iter()
        .filter_map(|name| {
            let number = name.strip_prefix(prefix)?.split('-').next()?.parse().ok()?;
            Some((number, name))
        })
        .collect();
    found.sort();
    Ok(found)
}

fn owner_of(name: &str) -> Option<&str> {
    name.strip_prefix(PREFIX)?.split_once('-').map(|(_, owner)| owner)
}

/// The path of the next directory with `prefix`, ending in `suffix`.
fn next_entry(backups: &Path, prefix: &str, suffix: &str) -> Result<PathBuf, Error> {
    let number = entries(backups, prefix)?.last().map_or(0, |(number, _)| *number) + 1;
    Ok(backups.join(format!("{prefix}{number:06}-{suffix}")))
}

/// Copies into `backups/.partial`, checks the copy and only then gives it its name, so that a
/// directory with a name is always a whole, checked copy.
fn make(dir: &DataDir, db: &Connection, backups: &Path, owner: &str, around: &Surroundings<'_>) -> Result<(), Error> {
    let partial = backups.join(PARTIAL);
    let made = room_for_copy(dir.path(), around).and_then(|size| {
        (around.say)(&format!("copying the database before the first start, {} MB", megabytes(size)));
        fill(dir, db, &partial)
    });
    let made = made.and_then(|()| {
        let named = next_entry(backups, PREFIX, owner)?;
        files::rename(&partial, &named)
    });
    if let Err(err) = made {
        // The next start removes what is left when this cannot.
        let _left = files::remove_tree(&partial);
        return Err(Error::wrap(Code::FailedPrecondition, "the database could not be backed up before the first write", err));
    }
    (around.say)("the database is copied");
    prune(backups)
}

fn megabytes(bytes: u64) -> u64 {
    bytes.div_ceil(1 << 20)
}

/// The size of the database and what lies beside it, if the disk has room for a copy.
fn room_for_copy(dir: &Path, around: &Surroundings<'_>) -> Result<u64, Error> {
    let mut size = files::size(&dir.join(DB_FILE_NAME))?;
    for side in SIDECARS {
        size = size.saturating_add(files::size(&dir.join(format!("{DB_FILE_NAME}{side}")))?);
    }
    room_for(dir, size, around.free)?;
    Ok(size)
}

/// Fails unless the disk of `dir` has room for a copy of `bytes`.
fn room_for(dir: &Path, bytes: u64, free: FreeSpace<'_>) -> Result<(), Error> {
    let (needed, free) = (bytes.saturating_add(SPARE), free(dir)?);
    if free < needed {
        let message = format!("not enough free disk space: the copy needs {} MB and {} MB are free", megabytes(needed), free >> 20);
        return Err(Error::new(Code::FailedPrecondition, message));
    }
    Ok(())
}

fn fill(dir: &DataDir, db: &Connection, partial: &Path) -> Result<(), Error> {
    files::private_dir(partial)?;
    let copy = partial.join(DB_FILE_NAME);
    copy_database(db, &copy)?;
    verify_copy(db, &copy)?;
    files::copy_accepted(dir.path(), partial)?;
    files::sync(partial)
}

/// Fails unless the file at `copy` reads through and holds what `source` holds.
pub(crate) fn verify_copy(source: &Connection, copy: &Path) -> Result<(), Error> {
    check(copy)?;
    if content(&open_copy(copy)?)? != content(source)? {
        return Err(Error::new(Code::Internal, "the copy does not hold what the database holds"));
    }
    Ok(())
}

/// Whether no host has opened `database` since it was copied from `copy`. A file that is not
/// there says that one has; one that cannot be read says nothing, and is an error.
///
/// The database is opened as a host opens it, so that a journal a host that died left beside it
/// is finished first: a reader alone could not.
// Not the store: the lock is held and nothing is migrated (`clippy.toml`).
#[allow(clippy::disallowed_methods)]
fn same_host(database: &Path, copy: &Path) -> Result<bool, Error> {
    let failed = |what, err: std::io::Error| Error::wrap(Code::Internal, what, err);
    if !database.try_exists().map_err(|err| failed("inspect the database", err))?
        || !copy.try_exists().map_err(|err| failed("inspect the copy", err))?
    {
        return Ok(false);
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let current = Connection::open_with_flags(database, flags).map_err(|err| db_error("open the database", err))?;
    Ok(content(&current)? == content(&open_copy(copy)?)?)
}

/// What the copy must agree on with its source: the tables, the migrations and the last host.
fn content(db: &Connection) -> Result<(i64, Option<String>, Option<String>), Error> {
    let failed = |err| db_error("compare the copy with the database", err);
    let tables: i64 = db.query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0)).map_err(failed)?;
    let has = |name: &str| {
        let sql = "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = ?1";
        db.query_row(sql, [name], |row| row.get::<_, i64>(0)).map(|found| found > 0).map_err(failed)
    };
    let text = |sql: &str| db.query_row(sql, [], |row| row.get::<_, Option<String>>(0)).optional().map(Option::flatten).map_err(failed);
    let mut migrations = None;
    if has("schema_migrations")? {
        migrations = text("SELECT group_concat(version || ':' || name) FROM (SELECT * FROM schema_migrations ORDER BY version)")?;
    }
    let mut host = None;
    if has("exec_host")? {
        host = text("SELECT lock_generation || ' ' || incarnation_id || ' ' || acquired_at FROM exec_host WHERE singleton = 1")?;
    }
    Ok((tables, migrations, host))
}

/// Copies page by page through SQLite, which reads what a journal or a write-ahead log beside the
/// database holds, and keeps row ids as they are. The new file is private from its creation.
// A copy is not the store: it has no lock and no migrations (`clippy.toml`).
#[allow(clippy::disallowed_methods)]
fn copy_database(from: &Connection, to: &Path) -> Result<(), Error> {
    files::create(to)?;
    let failed = |err| db_error("copy the database", err);
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let mut copy = Connection::open_with_flags(to, flags).map_err(failed)?;
    let step = rusqlite::backup::Backup::new(from, &mut copy).and_then(|backup| backup.step(-1)).map_err(failed)?;
    if step != rusqlite::backup::StepResult::Done {
        return Err(Error::new(Code::Internal, "the copy of the database did not finish"));
    }
    // A source in write-ahead mode would leave the copy needing two more files.
    copy.query_row("PRAGMA journal_mode=DELETE", [], |_| Ok(())).map_err(failed)?;
    copy.close().map_err(|(_, err)| failed(err))?;
    files::sync(to)
}

#[allow(clippy::disallowed_methods)]
fn open_copy(path: &Path) -> Result<Connection, Error> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    Connection::open_with_flags(path, flags).map_err(|err| db_error("open the copy", err))
}

/// Fails unless the database at `path` is one SQLite reads through without complaint.
fn check(path: &Path) -> Result<(), Error> {
    let failed = |err| db_error("check the copy of the database", err);
    let copy = open_copy(path)?;
    let verdict: String = copy.query_row("PRAGMA quick_check", [], |row| row.get(0)).map_err(failed)?;
    if verdict != "ok" {
        // The report names tables and rows and stays out of the message.
        return Err(Error::new(Code::FailedPrecondition, "the copy of the database is damaged"));
    }
    Ok(())
}

/// Keeps the first copy and the newest ones.
fn prune(backups: &Path) -> Result<(), Error> {
    let made = entries(backups, PREFIX)?;
    let newest = made.len().saturating_sub(KEPT_NEWEST);
    for (_, name) in made.iter().take(newest).skip(1) {
        files::remove_tree(&backups.join(name))?;
    }
    Ok(())
}
