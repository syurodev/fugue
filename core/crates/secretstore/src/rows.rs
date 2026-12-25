//! The statements shared by the calls of [`crate::SecretStore`]; they run on the storage thread.

use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_storage::db_error;
use fugue_storage::rusqlite::{Connection, OptionalExtension, Transaction};
use fugue_vault::{RecordBinding, Vault};

use crate::name::Scope;
use crate::store::{from_millis, meta, record_type, Meta, New, KEY_ID, META};

const MAX_SECRETS_PER_SCOPE: i64 = 512;
/// The journal rows that are kept.
const JOURNAL_RETENTION: i64 = 4096;

pub(crate) fn select(conn: &Connection, scope: Option<&Scope>) -> Result<Vec<Meta>, Error> {
    let failed = |e| db_error("query secret metadata", e);
    let filter = if scope.is_some() { " AND scope_kind = ?1 AND scope_id = ?2" } else { "" };
    let sql = format!("SELECT {META} FROM secret_records WHERE owner = ''{filter} ORDER BY scope_kind, scope_id, name");
    let mut statement = conn.prepare(&sql).map_err(failed)?;
    let rows = match scope {
        Some(scope) => statement.query_map((&scope.kind, &scope.id), meta),
        None => statement.query_map([], meta),
    };
    rows.and_then(Iterator::collect).map_err(failed)
}

/// Seals the value under the record's identity and writes the row.
pub(crate) fn upsert(tx: &Transaction<'_>, vault: &Vault, ids: &dyn IdGenerator, new: &New, now: i64) -> Result<Meta, Error> {
    let New { owner, scope, name, description, value } = new;
    let held: Option<(String, i64, String)> = tx
        .query_row(
            "SELECT secret_id, created_at, owner FROM secret_records WHERE scope_kind = ?1 AND scope_id = ?2 AND name = ?3",
            (&scope.kind, &scope.id, name),
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| db_error("lookup secret", e))?;
    let (secret_id, created, is_new) = match held {
        // A record never changes hands, whatever its name.
        Some((_, _, held_by)) if held_by != owner.as_str() => {
            return Err(Error::new(Code::SecretsInvalidName, "secret name is reserved"));
        }
        Some((id, created, _)) => (id, created, false),
        None => {
            let count: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM secret_records WHERE owner = ?1 AND scope_kind = ?2 AND scope_id = ?3",
                    (owner.as_str(), &scope.kind, &scope.id),
                    |r| r.get(0),
                )
                .map_err(|e| db_error("count secrets in scope", e))?;
            if count >= MAX_SECRETS_PER_SCOPE {
                return Err(Error::new(Code::SecretsLimitExceeded, "secret count limit for this scope reached"));
            }
            (ids.new_id().map_err(|e| Error::wrap(Code::Internal, "generate secret id", e))?, now, true)
        }
    };
    let record_type = record_type(scope, name);
    let binding = RecordBinding { record_type: &record_type, record_id: &secret_id, key_id: KEY_ID };
    let sealed = vault.seal_record(binding, value.reveal()).map_err(|e| Error::wrap(e.code(), "seal secret record", e))?;
    let written = if is_new {
        tx.execute(
            "INSERT INTO secret_records (secret_id, scope_kind, scope_id, name, description, key_id, sealed_value, created_at, updated_at, owner) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            (&secret_id, &scope.kind, &scope.id, name, description, KEY_ID, &sealed, created, now, owner.as_str()),
        )
    } else {
        tx.execute(
            "UPDATE secret_records SET description = ?1, key_id = ?2, sealed_value = ?3, updated_at = ?4 WHERE secret_id = ?5",
            (description, KEY_ID, &sealed, now, &secret_id),
        )
    };
    written.map_err(|e| db_error("upsert secret record", e))?;
    Ok(Meta {
        secret_id,
        scope: scope.clone(),
        name: name.clone(),
        description: description.clone(),
        created_at: from_millis(created),
        updated_at: from_millis(now),
    })
}

/// Appends a metadata-only journal row and prunes the oldest ones.
pub(crate) fn append(tx: &Transaction<'_>, kind: &str, meta: &Meta, now: i64) -> Result<u64, Error> {
    tx.execute(
        "INSERT INTO secret_events (kind, secret_id, scope_kind, scope_id, name, recorded_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (kind, &meta.secret_id, &meta.scope.kind, &meta.scope.id, &meta.name, now),
    )
    .map_err(|e| db_error("append secret change", e))?;
    let sequence = tx.last_insert_rowid();
    tx.execute(
        "DELETE FROM secret_events WHERE seq NOT IN (SELECT seq FROM secret_events ORDER BY seq DESC LIMIT ?1)",
        [JOURNAL_RETENTION],
    )
    .map_err(|e| db_error("prune secret journal", e))?;
    u64::try_from(sequence).map_err(|_| Error::new(Code::Internal, "negative secret change sequence"))
}
