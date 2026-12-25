//! The keyring in the one row of `vault_meta`, the port of `internal/vault/sql_store.go`.

use std::sync::{Arc, Weak};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_storage::rusqlite::{ffi, Error as SqlError, OptionalExtension};
use fugue_storage::{db_error, Store};

use crate::store::KeyringStore;

const ROW_ID: &str = "keyring";
/// Far above the few hundred bytes of a keyring. A larger one is not ours and is not read.
const MAX_KEYRING_BYTES: usize = 64 * 1024;
/// How long a call may wait for the storage thread before it is dropped unrun.
const START_DEADLINE: Duration = Duration::from_secs(10);

/// The [`KeyringStore`] over the database. Its calls block the calling thread without the async
/// runtime, so [`crate::Vault::new`] may make one there.
///
/// It shares the [`Store`]: at shutdown call [`crate::Vault::shutdown`] first, then
/// [`Store::close`].
pub struct SqlKeyringStore {
    store: Arc<Store>,
}

impl SqlKeyringStore {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }
}

fn check_size(keyring: &[u8]) -> Result<(), Error> {
    if keyring.len() > MAX_KEYRING_BYTES {
        return Err(Error::new(Code::Internal, "the keyring is too large"));
    }
    Ok(())
}

impl KeyringStore for SqlKeyringStore {
    fn load(&self) -> Result<Option<Vec<u8>>, Error> {
        self.store.call_blocking(START_DEADLINE, |conn| {
            let failed = |err| db_error("load the keyring", err);
            let row = conn.query_row("SELECT data FROM vault_meta WHERE id = ?1", [ROW_ID], |row| {
                let data = row.get_ref(0)?.as_blob()?;
                Ok(check_size(data).map(|()| data.to_vec()))
            });
            row.optional().map_err(failed)?.transpose()
        })
    }

    fn create(&self, keyring: &[u8], caller: &Weak<()>) -> Result<(), Error> {
        check_size(keyring)?;
        let data = keyring.to_vec();
        let caller = Weak::clone(caller);
        // A statement of its own is its own transaction: it has committed, with
        // `synchronous=FULL`, when `execute` returns.
        self.store.call_blocking(START_DEADLINE, move |conn| {
            // Asked on the storage thread: the call may have waited in its queue.
            if caller.strong_count() == 0 {
                return Err(Error::new(Code::Canceled, "vault setup was abandoned"));
            }
            match conn.execute("INSERT INTO vault_meta (id, data) VALUES (?1, ?2)", (ROW_ID, data)) {
                Ok(_) => Ok(()),
                Err(SqlError::SqliteFailure(failure, _)) if failure.extended_code == ffi::SQLITE_CONSTRAINT_PRIMARYKEY => {
                    Err(Error::new(Code::AlreadyExists, "a keyring is already stored"))
                }
                Err(err) => Err(db_error("store the keyring", err)),
            }
        })
    }
}
