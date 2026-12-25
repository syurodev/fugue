//! Setup and unlock: the operations that derive a key. Each runs whole on a blocking thread the
//! vault tracks, so a caller that goes away neither frees the slot early nor escapes the backoff.

use std::sync::{Arc, Weak};

use fugue_crypto::{Keyring, NewKeyring};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use tokio::runtime::Handle;
use tokio::sync::OwnedMutexGuard;

use crate::observe::State;
use crate::throttle::rate_limited;
use crate::vault::{Shared, Vault};

/// The shortest Master Password, in bytes, that setup accepts.
pub const MIN_MASTER_PASSWORD_BYTES: usize = 8;

#[derive(Clone, Copy)]
enum Opener {
    Password,
    RecoveryKey,
}

impl Vault {
    /// Creates the vault on first run and leaves it unlocked. It fails when a keyring exists, so a
    /// Master Password is chosen exactly once. The returned recovery key must be shown to the user
    /// and is never stored; it is returned even when a lock arrived meanwhile. A setup whose
    /// caller is gone before the keyring is stored stores nothing: nobody would get the key.
    pub async fn setup(&self, master_password: Secret<Vec<u8>>) -> Result<Secret<String>, Error> {
        if master_password.reveal().len() < MIN_MASTER_PASSWORD_BYTES {
            return Err(Error::new(Code::InvalidArgument, "master password is too short"));
        }
        self.running()?;
        let locks = self.shared.lifecycle().locks;
        let derive = self.derive_slot().await?;
        // Lives as long as this future: the work sees a caller that went away.
        let caller = Arc::new(());
        let waiting = Arc::downgrade(&caller);
        self.off_runtime(move |shared| {
            let _derive = derive;
            shared.setup(locks, master_password.reveal(), &waiting)
        })
        .await
    }

    /// Decrypts the data key with the Master Password. A [`Vault::lock`] made while it runs wins:
    /// the call succeeds and the vault stays locked.
    pub async fn unlock(&self, master_password: Secret<Vec<u8>>) -> Result<(), Error> {
        self.open(Opener::Password, master_password).await
    }

    /// [`Vault::unlock`] with the recovery key, which opens the same data key.
    pub async fn unlock_with_recovery(&self, recovery_key: Secret<Vec<u8>>) -> Result<(), Error> {
        self.open(Opener::RecoveryKey, recovery_key).await
    }

    /// The seconds before the next unlock attempt is allowed; 0 when one is.
    pub fn retry_after(&self) -> u64 {
        self.shared.throttle.retry_after()
    }

    /// [`Vault::retry_after`] as a function of its own, for a lock guard: a guard must not own a
    /// [`Vault`].
    pub fn retry_after_reader(&self) -> impl Fn() -> u64 + Send + Sync + 'static {
        let throttle = Arc::clone(&self.shared.throttle);
        move || throttle.retry_after()
    }

    async fn open(&self, opener: Opener, secret: Secret<Vec<u8>>) -> Result<(), Error> {
        self.running()?;
        let locks = self.shared.lifecycle().locks;
        let Ok(attempt) = self.shared.attempt.clone().try_lock_owned() else {
            return Err(rate_limited(1));
        };
        let retry = self.shared.throttle.retry_after();
        if retry > 0 {
            return Err(rate_limited(retry));
        }
        if secret.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "vault secret is required"));
        }
        let derive = self.derive_slot().await?;
        self.off_runtime(move |shared| {
            let _held = (attempt, derive);
            shared.open(locks, opener, secret.reveal())
        })
        .await
    }

    fn running(&self) -> Result<(), Error> {
        if self.shared.stop.is_cancelled() {
            return Err(shutting_down());
        }
        Ok(())
    }

    /// Waits for the derive slot, or until shutdown: the work holding it may never end.
    async fn derive_slot(&self) -> Result<OwnedMutexGuard<()>, Error> {
        let slot = self.shared.derive.clone().lock_owned();
        self.shared.stop.run_until_cancelled(slot).await.ok_or_else(shutting_down)
    }

    async fn off_runtime<T: Send + 'static>(&self, work: impl FnOnce(&Shared) -> Result<T, Error> + Send + 'static) -> Result<T, Error> {
        let runtime = Handle::try_current().map_err(|_| Error::new(Code::FailedPrecondition, "vault needs an async runtime"))?;
        // Held until the work is spawned, so a shutdown that starts meanwhile waits for it.
        let starting = self.shared.work.token();
        self.running()?;
        let shared = self.shared.clone();
        let running = self.shared.work.spawn_blocking_on(move || work(&shared), &runtime);
        drop(starting);
        running.await.map_err(|err| Error::wrap(Code::Internal, "vault work failed", err))?
    }
}

fn shutting_down() -> Error {
    Error::new(Code::Canceled, "vault is shutting down")
}

/// A store's failure. `permission_denied` is what a wrong secret answers, and the host tells the
/// user so: from a store it is `internal`.
fn store_error(what: &'static str, err: Error) -> Error {
    let code = match err.code() {
        Code::PermissionDenied => Code::Internal,
        code => code,
    };
    Error::wrap(code, what, err)
}

impl Shared {
    fn load(&self) -> Result<Option<Vec<u8>>, Error> {
        self.store.load().map_err(|err| store_error("load the keyring failed", err))
    }

    /// The refusal of a setup over an existing keyring. A vault that believed it had none moves
    /// to locked: a keyring appeared, or an earlier save failed after it was written.
    fn already_configured(&self) -> Error {
        let lifecycle = self.lifecycle();
        if self.read().snapshot.state == State::NotConfigured {
            self.transition(&lifecycle, State::Locked, None);
        }
        Error::new(Code::AlreadyExists, "vault is already configured")
    }

    fn setup(&self, locks: u64, master_password: &[u8], caller: &Weak<()>) -> Result<Secret<String>, Error> {
        if self.load()?.is_some() {
            return Err(self.already_configured());
        }
        let NewKeyring { keyring, data_key, recovery_key } = Keyring::create(self.random.as_ref(), master_password)
            .map_err(|err| Error::wrap(err.code(), "create the keyring failed", err))?;
        let stored = keyring.to_json()?;
        if caller.strong_count() == 0 {
            return Err(Error::new(Code::Canceled, "vault setup was abandoned"));
        }
        self.store.create(&stored, caller).map_err(|err| match err.code() {
            Code::AlreadyExists => self.already_configured(),
            _ => store_error("save the keyring failed", err),
        })?;
        self.install(locks, data_key);
        self.throttle.reset();
        Ok(recovery_key)
    }

    fn open(&self, locks: u64, opener: Opener, secret: &[u8]) -> Result<(), Error> {
        if self.read().snapshot.state == State::NotConfigured {
            return Err(Error::new(Code::FailedPrecondition, "vault is not configured"));
        }
        let stored = self.load()?.ok_or_else(|| Error::new(Code::NotFound, "keyring not found"))?;
        // A stored keyring that does not parse is not the caller's mistake (ADR 0006).
        let keyring = Keyring::from_json(&stored).map_err(|err| Error::wrap(Code::Internal, "decode keyring failed", err))?;
        let opened = match opener {
            Opener::Password => keyring.unlock_with_password(secret),
            Opener::RecoveryKey => keyring.unlock_with_recovery(secret),
        };
        let data_key = opened.map_err(|err| {
            if err.code() == Code::PermissionDenied {
                self.throttle.record_failure();
            }
            Error::wrap(err.code(), "unlock failed", err)
        })?;
        self.install(locks, data_key);
        self.throttle.reset();
        Ok(())
    }

    /// Installs the key and unlocks, unless the vault was locked since `locks` was read: then the
    /// key is dropped, which wipes it.
    fn install(&self, locks: u64, data_key: Secret<Vec<u8>>) {
        let lifecycle = self.lifecycle();
        if lifecycle.locks == locks {
            self.transition(&lifecycle, State::Unlocked, Some(data_key));
        } else if self.read().snapshot.state == State::NotConfigured {
            self.transition(&lifecycle, State::Locked, None);
        }
    }
}
