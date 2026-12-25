//! The rows of `credential_accounts`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_platform::redact::Secret;
use fugue_storage::rusqlite::{self, OptionalExtension, Params, Row};
use fugue_storage::{db_error, Store};
use fugue_vault::{RecordBinding, Vault};

use crate::account::{validate_kind, Account, Kind, LimitWindow, Provider};
use crate::secret::{self, ChatGptTokens};
use crate::usage::merge_windows;

const COLUMNS: &str = "id, provider, kind, label, signed_in, exhausted_until, cooldown_until, usage, observed_at, created_at";
const MAX_LABEL_BYTES: usize = 200;
const KEY_ID: &str = "v1";

fn millis(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
}

fn time(ms: i64) -> Option<SystemTime> {
    u64::try_from(ms).ok().filter(|ms| *ms != 0).map(|ms| UNIX_EPOCH + Duration::from_millis(ms))
}

/// The record type binds provider and kind, so a row whose scope was edited cannot be opened.
fn record_type(provider: &str, kind: &str) -> String {
    format!("credentials.account.{provider}.{kind}")
}

fn not_found() -> Error {
    Error::new(Code::NotFound, "account not found")
}

fn windows(stored: &str) -> Result<Vec<LimitWindow>, Error> {
    let windows: Option<Vec<LimitWindow>> =
        serde_json::from_str(stored).map_err(|_| Error::new(Code::Internal, "decode the account usage failed"))?;
    Ok(windows.unwrap_or_default())
}

fn account(row: &Row<'_>) -> rusqlite::Result<Result<Account, Error>> {
    let (provider, kind, usage): (String, String, String) = (row.get(1)?, row.get(2)?, row.get(7)?);
    let (Some(provider), Some(kind)) = (Provider::parse(&provider), Kind::parse(&kind)) else {
        return Ok(Err(Error::new(Code::Internal, "read the account failed")));
    };
    let usage = match windows(&usage) {
        Ok(usage) => usage,
        Err(err) => return Ok(Err(err)),
    };
    Ok(Ok(Account {
        id: row.get(0)?,
        provider,
        kind,
        label: row.get(3)?,
        signed_in: row.get(4)?,
        exhausted_until: time(row.get(5)?),
        cooldown_until: time(row.get(6)?),
        usage,
        observed_at: time(row.get(8)?),
        created_at: time(row.get(9)?),
    }))
}

/// Keeps the accounts.
pub struct Book {
    store: Arc<Store>,
    vault: Vault,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl Book {
    /// A book over `store`, sealed by `vault`.
    pub fn new(store: Arc<Store>, vault: Vault, clock: Arc<dyn Clock>, ids: Arc<dyn IdGenerator>) -> Self {
        Self { store, vault, clock, ids, locks: Mutex::default() }
    }

    /// One account.
    pub async fn get(&self, id: &str) -> Result<Account, Error> {
        let id = id.to_owned();
        self.store
            .call(move |conn| {
                let sql = format!("SELECT {COLUMNS} FROM credential_accounts WHERE id = ?1");
                let found = conn.query_row(&sql, [&id], account).optional();
                found.map_err(|e| db_error("read the account", e))?.ok_or_else(not_found)?
            })
            .await
    }

    /// Every account, oldest first.
    pub async fn list(&self) -> Result<Vec<Account>, Error> {
        self.store
            .call(|conn| {
                let failed = |e| db_error("list accounts", e);
                let sql = format!("SELECT {COLUMNS} FROM credential_accounts ORDER BY created_at, id");
                let mut statement = conn.prepare(&sql).map_err(failed)?;
                let rows = statement.query_map([], account).map_err(failed)?;
                rows.map(|row| row.map_err(failed)?).collect()
            })
            .await
    }

    /// Runs one statement that must touch the account's row.
    async fn update<P>(&self, what: &'static str, sql: &'static str, params: P) -> Result<(), Error>
    where
        P: Params + Send + 'static,
    {
        self.store
            .call(move |conn| match conn.execute(sql, params).map_err(|e| db_error(what, e))? {
                0 => Err(not_found()),
                _ => Ok(()),
            })
            .await
    }

    /// Removes an account and its sealed secret.
    pub async fn delete(&self, id: &str) -> Result<(), Error> {
        self.update("delete the account", "DELETE FROM credential_accounts WHERE id = ?1", [id.to_owned()]).await?;
        self.locks.lock().unwrap_or_else(PoisonError::into_inner).remove(id);
        Ok(())
    }

    /// Records whether the provider still accepts the credential.
    pub async fn set_signed_in(&self, id: &str, signed_in: bool) -> Result<(), Error> {
        let sql = "UPDATE credential_accounts SET signed_in = ?1 WHERE id = ?2";
        self.update("update the sign-in state", sql, (signed_in, id.to_owned())).await
    }

    /// Records when a limit refusal says the account is usable again; only moves later.
    pub async fn mark_exhausted(&self, id: &str, until: SystemTime) -> Result<(), Error> {
        let sql = "UPDATE credential_accounts SET exhausted_until = max(exhausted_until, ?1) WHERE id = ?2";
        self.update("mark the account exhausted", sql, (millis(until), id.to_owned())).await
    }

    /// Keeps the account out of selection until `until`; only moves later.
    pub async fn mark_cooldown(&self, id: &str, until: SystemTime) -> Result<(), Error> {
        let sql = "UPDATE credential_accounts SET cooldown_until = max(cooldown_until, ?1) WHERE id = ?2";
        self.update("put the account on cooldown", sql, (millis(until), id.to_owned())).await
    }

    /// Merges the readings by label. Readings that are all stale, or none, change nothing.
    pub async fn save_usage(&self, id: &str, fresh: Vec<LimitWindow>) -> Result<(), Error> {
        if fresh.iter().any(|w| !w.used_percent.is_finite()) {
            return Err(Error::new(Code::Internal, "encode the account usage failed"));
        }
        let (id, now) = (id.to_owned(), self.clock.now());
        self.store
            .call(move |conn| {
                let failed = |e| db_error("save usage", e);
                let tx = conn.transaction().map_err(failed)?;
                let stored: Option<String> =
                    tx.query_row("SELECT usage FROM credential_accounts WHERE id = ?1", [&id], |r| r.get(0)).optional().map_err(failed)?;
                let (merged, accepted) = merge_windows(&windows(&stored.ok_or_else(not_found)?)?, &fresh);
                if !accepted {
                    return Ok(());
                }
                let encoded = serde_json::to_string(&merged).map_err(|_| Error::new(Code::Internal, "encode the account usage failed"))?;
                tx.execute("UPDATE credential_accounts SET usage = ?1, observed_at = ?2 WHERE id = ?3", (encoded, millis(now), &id))
                    .map_err(failed)?;
                tx.commit().map_err(failed)
            })
            .await
    }

    fn seal(&self, provider: Provider, kind: Kind, id: &str, plaintext: &[u8]) -> Result<Vec<u8>, Error> {
        let record_type = record_type(provider.as_str(), kind.as_str());
        let binding = RecordBinding { record_type: &record_type, record_id: id, key_id: KEY_ID };
        self.vault.seal_record(binding, plaintext).map_err(|e| Error::wrap(e.code(), "seal the credential failed", e))
    }

    async fn add(&self, provider: Provider, kind: Kind, label: &str, plaintext: Secret<Vec<u8>>) -> Result<Account, Error> {
        validate_kind(provider, kind)?;
        // Go's `strings.TrimSpace` and `trim` take the same characters.
        let label = label.trim().to_owned();
        if label.is_empty() || label.len() > MAX_LABEL_BYTES {
            return Err(Error::new(Code::InvalidArgument, "account label is empty or too long"));
        }
        let id = self.ids.new_id().map_err(|e| Error::wrap(Code::Internal, "account id failed", e))?;
        let sealed = self.seal(provider, kind, &id, plaintext.reveal())?;
        let created = millis(self.clock.now());
        let added = Account {
            id: id.clone(),
            provider,
            kind,
            label: label.clone(),
            signed_in: true,
            exhausted_until: None,
            cooldown_until: None,
            usage: Vec::new(),
            observed_at: None,
            created_at: time(created),
        };
        self.store
            .call(move |conn| {
                conn.execute(
                    "INSERT INTO credential_accounts (id, provider, kind, label, signed_in, secret, created_at) \
                     VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6)",
                    (&id, provider.as_str(), kind.as_str(), &label, &sealed, created),
                )
                .map(drop)
                .map_err(|e| db_error("add the account", e))
            })
            .await?;
        Ok(added)
    }

    /// Adds an account that authenticates with an API key.
    pub async fn add_api_key(&self, provider: Provider, label: &str, key: Secret<Vec<u8>>) -> Result<Account, Error> {
        if key.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "api key is empty"));
        }
        self.add(provider, Kind::ApiKey, label, key).await
    }

    /// Adds an OpenAI account that signed in with ChatGPT.
    pub async fn add_chatgpt(&self, label: &str, tokens: &ChatGptTokens) -> Result<Account, Error> {
        let plaintext = secret::encode(tokens)?;
        self.add(Provider::OpenAi, Kind::ChatGpt, label, plaintext).await
    }

    /// The secret of an account of kind `want`.
    async fn open(&self, id: &str, want: Kind) -> Result<Secret<Vec<u8>>, Error> {
        let (vault, id) = (self.vault.clone(), id.to_owned());
        self.store
            .call(move |conn| {
                let row = conn
                    .query_row("SELECT provider, kind, secret FROM credential_accounts WHERE id = ?1", [&id], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Vec<u8>>(2)?))
                    })
                    .optional()
                    .map_err(|e| db_error("read the credential", e))?;
                let (provider, kind, sealed) = row.ok_or_else(not_found)?;
                if kind != want.as_str() {
                    return Err(Error::new(Code::FailedPrecondition, "the account does not hold that kind of credential"));
                }
                let record_type = record_type(&provider, &kind);
                let binding = RecordBinding { record_type: &record_type, record_id: &id, key_id: KEY_ID };
                vault.open_record(binding, &sealed).map_err(|e| Error::wrap(e.code(), "open the credential failed", e))
            })
            .await
    }

    /// The key of an API-key account.
    pub async fn api_key(&self, id: &str) -> Result<Secret<Vec<u8>>, Error> {
        self.open(id, Kind::ApiKey).await
    }

    /// The tokens of a ChatGPT account.
    pub async fn chatgpt_tokens(&self, id: &str) -> Result<ChatGptTokens, Error> {
        secret::decode(self.open(id, Kind::ChatGpt).await?.reveal())
    }

    fn lock_of(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(self.locks.lock().unwrap_or_else(PoisonError::into_inner).entry(id.to_owned()).or_default())
    }

    /// Runs `refresh` over the stored tokens under the account's lock, so two callers never spend
    /// one refresh token, and stores what it returns; `None` means nothing changed. It runs as a
    /// task of its own: a caller that goes away cannot lose tokens the provider already rotated.
    pub async fn refresh_chatgpt<F, R>(self: &Arc<Self>, id: &str, refresh: F) -> Result<ChatGptTokens, Error>
    where
        F: FnOnce(ChatGptTokens) -> R + Send + 'static,
        R: std::future::Future<Output = Result<Option<ChatGptTokens>, Error>> + Send,
    {
        let (book, id) = (Arc::clone(self), id.to_owned());
        let work = tokio::spawn(async move {
            let lock = book.lock_of(&id);
            let _held = lock.lock().await;
            let current = book.chatgpt_tokens(&id).await?;
            let next = refresh(current.clone()).await.map_err(|e| Error::wrap(e.code(), "refresh the tokens failed", e))?;
            let Some(next) = next else { return Ok(current) };
            if next.client_id != current.client_id {
                return Err(Error::new(Code::InvalidArgument, "the client id of an account cannot change"));
            }
            let sealed = book.seal(Provider::OpenAi, Kind::ChatGpt, &id, secret::encode(&next)?.reveal())?;
            let sql = "UPDATE credential_accounts SET secret = ?1, signed_in = 1 WHERE id = ?2";
            book.update("store the tokens", sql, (sealed, id)).await?;
            Ok(next)
        });
        work.await.map_err(|e| Error::wrap(Code::Internal, "refresh the tokens failed", e))?
    }
}
