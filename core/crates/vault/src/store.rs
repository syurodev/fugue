//! The persistence boundary of the vault.

use std::sync::Weak;

use fugue_platform::errcode::Error;

/// Persists the one vault keyring, as the JSON it is stored as: the wrapped data key and the KDF
/// parameters, never the data key or the Master Password. The vault parses the bytes, so a store
/// only moves them.
///
/// A failure is `internal`, `unavailable`, `canceled` or `deadline_exceeded`, plus
/// `already_exists` from [`KeyringStore::create`]; the vault reports `permission_denied` as
/// `internal`, because from an unlock it means a wrong secret.
///
/// The calls may block: the vault makes them off the async runtime, except the one in
/// [`crate::Vault::new`].
pub trait KeyringStore: Send + Sync {
    /// The stored keyring, or `None` when the store confirms there is none. Anything it cannot
    /// confirm is an error: the vault then stays locked.
    fn load(&self) -> Result<Option<Vec<u8>>, Error>;

    /// Stores the first keyring. It must never replace one that exists: that would lose every
    /// record sealed under it. An existing keyring is `already_exists`.
    ///
    /// `caller` is dead once nobody waits for the setup, and so for its recovery key. A store that
    /// makes the write wait checks it last, right before writing: then it stores nothing and is
    /// `canceled`.
    fn create(&self, keyring: &[u8], caller: &Weak<()>) -> Result<(), Error>;
}
