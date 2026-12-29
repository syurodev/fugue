//! The rows. Every statement runs on the storage thread; a value is sealed or opened there, and a
//! write commits only while the vault is still in the unlocked epoch it started in.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_platform::redact::Secret;
use fugue_secrets::{Kind, KnownValue};
use fugue_storage::rusqlite::{OptionalExtension, Row};
use fugue_storage::{db_error, erase_log, Store};
use fugue_vault::{RecordBinding, State, Vault};

use crate::name::{validate_name, validate_owned_name, validate_public_name, validate_scope, Owner, Scope};
use crate::rows::{append, select, upsert};
use crate::service::{Change, Snapshot};

const MAX_DESCRIPTION_BYTES: usize = 256;
pub(crate) const MAX_VALUE_BYTES: usize = 64 * 1024;
/// The shortest stored value the redactor is given.
pub const KNOWN_VALUE_MIN_BYTES: usize = 8;
const RECORD_TYPE: &str = "secret_record";
pub(crate) const KEY_ID: &str = "v1";
pub(crate) const META: &str = "secret_id, scope_kind, scope_id, name, description, created_at, updated_at";

/// The unsealed facts of one stored secret.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct Meta {
    pub secret_id: String,
    pub scope: Scope,
    pub name: String,
    pub description: String,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

/// Why the journal could not be read from a cursor.
#[derive(Debug)]
pub enum ChangesError {
    /// The rows after the cursor were pruned: take a snapshot again.
    TooOld,
    /// The read failed.
    Failed(Error),
}

fn millis(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
}

pub(crate) fn from_millis(ms: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).unwrap_or(0))
}

pub(crate) fn meta(row: &Row<'_>) -> fugue_storage::rusqlite::Result<Meta> {
    Ok(Meta {
        secret_id: row.get(0)?,
        scope: Scope { kind: row.get(1)?, id: row.get(2)? },
        name: row.get(3)?,
        description: row.get(4)?,
        created_at: from_millis(row.get(5)?),
        updated_at: from_millis(row.get(6)?),
    })
}

/// The record type binds the whole scope and name, so an edited row cannot be opened.
pub(crate) fn record_type(scope: &Scope, name: &str) -> String {
    format!("{RECORD_TYPE}:{}:{}:{name}", scope.kind, scope.id)
}

fn not_found() -> Error {
    Error::new(Code::StoreRecordNotFound, "secret not found")
}

/// What [`SecretStore::known_values`] read.
#[derive(Default)]
pub struct KnownValues {
    /// The values of the rows that opened.
    pub values: Vec<KnownValue>,
    /// The first row that did not.
    pub failed: Option<Error>,
}

fn open_row(vault: &Vault, row: &Row<'_>) -> Result<Secret<Vec<u8>>, Error> {
    let failed = |e| db_error("read secret record", e);
    let id: String = row.get(0).map_err(failed)?;
    let scope = Scope { kind: row.get(1).map_err(failed)?, id: row.get(2).map_err(failed)? };
    let record_type = record_type(&scope, &row.get::<_, String>(3).map_err(failed)?);
    let key_id: String = row.get(4).map_err(failed)?;
    let sealed: Vec<u8> = row.get(5).map_err(failed)?;
    vault.open_record(RecordBinding { record_type: &record_type, record_id: &id, key_id: &key_id }, &sealed)
}

/// The store of `secret_records` and `secret_events`.
#[derive(Clone)]
pub struct SecretStore {
    store: Arc<Store>,
    vault: Vault,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
}

pub(crate) struct New {
    pub(crate) owner: Owner,
    pub(crate) scope: Scope,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) value: Secret<Vec<u8>>,
}

pub(crate) fn value_size() -> Error {
    Error::new(Code::SecretsValueTooLarge, "secret value must be between 1 byte and 64 KiB")
}

impl SecretStore {
    /// A store over `store`, sealed by `vault`.
    pub fn new(store: Arc<Store>, vault: Vault, clock: Arc<dyn Clock>, ids: Arc<dyn IdGenerator>) -> Self {
        Self { store, vault, clock, ids }
    }

    /// The vault that seals the values.
    pub fn vault(&self) -> &Vault {
        &self.vault
    }

    /// Fails closed unless the vault is unlocked.
    pub fn require_unlocked(&self) -> Result<(), Error> {
        if self.vault.snapshot().state != State::Unlocked {
            return Err(Error::new(Code::FailedPrecondition, "vault is locked"));
        }
        Ok(())
    }

    /// The user secrets, all of them or one scope's. Works while locked.
    pub async fn list(&self, scope: Option<Scope>) -> Result<Vec<Meta>, Error> {
        let scope = match scope {
            Some(scope) if scope.kind.is_empty() && !scope.id.is_empty() => {
                return Err(Error::new(Code::InvalidArgument, "scope_id filter requires scope_kind"));
            }
            Some(scope) if scope.kind.is_empty() => None,
            other => other,
        };
        if let Some(scope) = &scope {
            validate_scope(scope)?;
        }
        self.store.call(move |conn| select(conn, scope.as_ref())).await
    }

    /// The metadata and the journal position of one consistent read.
    pub async fn snapshot(&self) -> Result<Snapshot, Error> {
        self.store
            .call(|conn| {
                let tx = conn.transaction().map_err(|e| db_error("begin secret snapshot", e))?;
                let sequence: Option<i64> = tx
                    .query_row("SELECT MAX(seq) FROM secret_events", [], |r| r.get(0))
                    .map_err(|e| db_error("read secret snapshot sequence", e))?;
                let secrets = select(&tx, None)?;
                Ok(Snapshot { secrets, sequence: u64::try_from(sequence.unwrap_or(0)).unwrap_or(0) })
            })
            .await
    }

    /// Every journal row after `after`, oldest first.
    pub async fn changes_since(&self, after: u64) -> Result<Vec<Change>, ChangesError> {
        let after = i64::try_from(after).unwrap_or(i64::MAX);
        let changes = self
            .store
            .call(move |conn| {
                let tx = conn.transaction().map_err(|e| db_error("begin secret catch-up", e))?;
                let oldest: Option<i64> = tx
                    .query_row("SELECT MIN(seq) FROM secret_events", [], |r| r.get(0))
                    .map_err(|e| db_error("read secret journal oldest row", e))?;
                if oldest.is_some_and(|oldest| after > 0 && after < oldest - 1) {
                    return Ok(None);
                }
                let mut statement = tx
                    .prepare("SELECT seq, kind, secret_id, scope_kind, scope_id, name FROM secret_events WHERE seq > ?1 ORDER BY seq")
                    .map_err(|e| db_error("query secret changes", e))?;
                let rows = statement.query_map([after], |r| {
                    Ok(Change {
                        sequence: u64::try_from(r.get::<_, i64>(0)?).unwrap_or(0),
                        kind: r.get(1)?,
                        secret_id: r.get(2)?,
                        scope: Scope { kind: r.get(3)?, id: r.get(4)? },
                        name: r.get(5)?,
                    })
                });
                rows.and_then(Iterator::collect).map(Some).map_err(|e| db_error("scan secret change", e))
            })
            .await
            .map_err(ChangesError::Failed)?;
        changes.ok_or(ChangesError::TooOld)
    }

    /// Creates or replaces a user secret; returns it and its journal sequence.
    pub async fn put(&self, scope: Scope, name: &str, description: &str, value: Secret<Vec<u8>>) -> Result<(Meta, u64), Error> {
        validate_public_name(name)?;
        self.write(New { owner: Owner::User, scope, name: name.to_owned(), description: description.to_owned(), value }).await
    }

    /// Creates or replaces a record of a host service; it is not journaled.
    pub async fn put_owned(
        &self,
        owner: Owner,
        scope: Scope,
        name: &str,
        description: &str,
        value: Secret<Vec<u8>>,
    ) -> Result<Meta, Error> {
        validate_owned_name(owner, name)?;
        let new = New { owner, scope, name: name.to_owned(), description: description.to_owned(), value };
        Ok(self.write(new).await?.0)
    }

    async fn write(&self, new: New) -> Result<(Meta, u64), Error> {
        validate_scope(&new.scope)?;
        validate_name(&new.name)?;
        if new.description.len() > MAX_DESCRIPTION_BYTES {
            return Err(Error::new(Code::InvalidArgument, "secret description must be valid UTF-8 and at most 256 bytes"));
        }
        if new.value.is_empty() || new.value.reveal().len() > MAX_VALUE_BYTES {
            return Err(value_size());
        }
        self.require_unlocked()?;
        let epoch = self.vault.snapshot();
        let (vault, ids, now) = (self.vault.clone(), Arc::clone(&self.ids), self.clock.now());
        self.store
            .call(move |conn| {
                let tx = conn.transaction().map_err(|e| db_error("begin put secret", e))?;
                let written = upsert(&tx, &vault, ids.as_ref(), &new, millis(now))?;
                let sequence = match new.owner {
                    Owner::User => append(&tx, "secret_put", &written, millis(now))?,
                    _ => 0,
                };
                vault.with_unlocked(&epoch, || tx.commit().map_err(|e| db_error("commit put secret", e)))?;
                // The value this one overwrote leaves the log too, now or at a later call.
                let _owed = erase_log(conn);
                Ok((written, sequence))
            })
            .await
    }

    /// Removes a user secret; a record of a host service is not found.
    pub async fn delete(&self, secret_id: &str) -> Result<(Meta, u64), Error> {
        self.remove(Owner::User, secret_id).await
    }

    /// The metadata of the records of `owner`, which the public list leaves out.
    pub async fn list_owned(&self, owner: Owner) -> Result<Vec<Meta>, Error> {
        self.store
            .call(move |conn| {
                let failed = |e| db_error("list owned secrets", e);
                let sql = format!("SELECT {META} FROM secret_records WHERE owner = ?1");
                let mut statement = conn.prepare(&sql).map_err(failed)?;
                let rows = statement.query_map([owner.as_str()], meta);
                rows.and_then(Iterator::collect).map_err(failed)
            })
            .await
    }

    /// Removes a record of `owner`.
    pub async fn delete_owned(&self, owner: Owner, secret_id: &str) -> Result<(), Error> {
        if owner == Owner::User {
            return Err(Error::new(Code::InvalidArgument, "unknown secret owner"));
        }
        self.remove(owner, secret_id).await.map(|_| ())
    }

    async fn remove(&self, owner: Owner, secret_id: &str) -> Result<(Meta, u64), Error> {
        if secret_id.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "secret_id is required"));
        }
        self.require_unlocked()?;
        let epoch = self.vault.snapshot();
        let (vault, now, id) = (self.vault.clone(), self.clock.now(), secret_id.to_owned());
        self.store
            .call(move |conn| {
                let tx = conn.transaction().map_err(|e| db_error("begin delete secret", e))?;
                let sql = format!("SELECT {META} FROM secret_records WHERE secret_id = ?1 AND owner = ?2");
                let found = tx.query_row(&sql, (&id, owner.as_str()), meta).optional();
                let found = found.map_err(|e| db_error("lookup secret for delete", e))?.ok_or_else(not_found)?;
                tx.execute("DELETE FROM secret_records WHERE secret_id = ?1", [&id]).map_err(|e| db_error("delete secret record", e))?;
                let sequence = match owner {
                    Owner::User => append(&tx, "secret_deleted", &found, millis(now))?,
                    _ => 0,
                };
                vault.with_unlocked(&epoch, || tx.commit().map_err(|e| db_error("commit delete secret", e)))?;
                // What was removed leaves the log too, now or at a later call.
                let _owed = erase_log(conn);
                Ok((found, sequence))
            })
            .await
    }

    /// The value of a record of `owner`; a record of another is not found, so an agent answer can
    /// never carry a host service's secret. Use it inside [`Vault::with_unlocked`] when a lock
    /// must refuse the use.
    pub async fn open(&self, owner: Owner, secret_id: &str) -> Result<Secret<Vec<u8>>, Error> {
        if secret_id.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "secret_id is required"));
        }
        self.require_unlocked()?;
        let (vault, id) = (self.vault.clone(), secret_id.to_owned());
        self.store
            .call(move |conn| {
                let sql = "SELECT scope_kind, scope_id, name, key_id, sealed_value FROM secret_records WHERE secret_id = ?1 AND owner = ?2";
                let row = conn
                    .query_row(sql, (&id, owner.as_str()), |r| {
                        let scope = Scope { kind: r.get(0)?, id: r.get(1)? };
                        Ok((scope, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Vec<u8>>(4)?))
                    })
                    .optional()
                    .map_err(|e| db_error("read secret record", e))?;
                let (scope, name, key_id, sealed) = row.ok_or_else(not_found)?;
                let record_type = record_type(&scope, &name);
                let binding = RecordBinding { record_type: &record_type, record_id: &id, key_id: &key_id };
                vault.open_record(binding, &sealed).map_err(|e| Error::wrap(e.code(), "open secret record", e))
            })
            .await
    }

    /// Every stored value of at least eight bytes, for the redactor; none while locked. A row
    /// that does not open is left out, so that it cannot unmask the others.
    pub async fn known_values(&self) -> Result<KnownValues, Error> {
        if self.vault.snapshot().state != State::Unlocked {
            return Ok(KnownValues::default());
        }
        let vault = self.vault.clone();
        self.store
            .call(move |conn| {
                let failed = |e| db_error("read secret records for known values", e);
                let mut statement = conn
                    .prepare("SELECT secret_id, scope_kind, scope_id, name, key_id, sealed_value FROM secret_records")
                    .map_err(failed)?;
                let mut rows = statement.query([]).map_err(failed)?;
                let mut out = KnownValues::default();
                while let Some(row) = rows.next().map_err(failed)? {
                    match open_row(&vault, row) {
                        Ok(value) if value.reveal().len() >= KNOWN_VALUE_MIN_BYTES => {
                            out.values.push(KnownValue { value, kind: Kind::Vault, key: String::new() });
                        }
                        Ok(_) => {}
                        // Locked half way: nothing, not a part.
                        Err(_) if vault.snapshot().state != State::Unlocked => return Ok(KnownValues::default()),
                        Err(e) => {
                            out.failed.get_or_insert(Error::wrap(e.code(), "open secret for known values", e));
                        }
                    }
                }
                Ok(out)
            })
            .await
    }
}
